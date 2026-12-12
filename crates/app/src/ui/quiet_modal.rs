//! 「导出到 Quiet」弹窗：
//! 自动调用本机 `quiet` CLI 列举 Quiet 库与多级文件夹树，支持搜索文件夹、新建子文件夹、
//! 选择是否附带划词高亮与批注、导入后在 Quiet 中打开；若本机未装 CLI 则给出按平台的引导，
//! 单篇文章仍保留手动导出 `.xml` 的兜底入口。
//!
//! 视觉与 `settings_modal.rs` 同源：同一套 `RADIUS_*` / `Palette` token、同心圆角、
//! 设置风格卡片与 iOS 开关，不另造第二套风格。

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::api::{ItemId, ItemKind};
use crate::bg::Job;
use crate::palette::{
    alpha_mul, Palette, RADIUS_CARD, RADIUS_CHIP, RADIUS_CONTROL, RADIUS_DIALOG,
};
use crate::quiet_cli::{QuietFolder, QuietLibrary};
use crate::ui::widgets::*;
use crate::AppView;

const DIALOG_W: f32 = 620.0;
/// 固定顶栏 + 滚动正文 + 固定底栏：小窗口下底栏也绝不裁切。
const DIALOG_H: f32 = 720.0;
const DIALOG_MIN_H: f32 = 360.0;
const FOLDER_LIST_H: f32 = 280.0;
const FOLDER_ROW_H: f32 = 30.0;
/// 库下拉菜单相对「目标位置」分区的顶部偏移（11px 标签 + 8px 间距 + 32px 选择行 + 4px）。
const LIB_MENU_TOP: f32 = 59.0;

const CLI_MISSING_HELP: &str = if cfg!(target_os = "windows") {
    "未检测到 quiet 命令。请确认已安装 Quiet 桌面版，且命令行已加入系统 PATH，然后重新检测。"
} else if cfg!(target_os = "macos") {
    "未检测到 quiet 命令。请在 Quiet「设置 → Agent」中安装命令行工具，然后重新检测。"
} else {
    "未检测到 quiet 命令。请安装 Quiet CLI 并确保它在 PATH 中，然后重新检测。"
};

pub(crate) struct QuietExportDialog {
    pub ids: Vec<ItemId>,
    pub title_input: Entity<InputState>,
    pub search_input: Entity<InputState>,
    pub search_text: String,
    /// 标题框 / 搜索框是否持有焦点：裸 Enter 不误触导出的判定依据。
    pub title_focused: bool,
    pub search_focused: bool,
    pub _subs: Vec<Subscription>,
    pub cli_bin: Option<PathBuf>,
    pub loading_libs: bool,
    pub loading_folders: bool,
    pub exporting: bool,
    /// 内联新建子文件夹进行中（防连按 Enter 重复 mkdir）。
    pub creating_folder: bool,
    pub error: Option<String>,
    pub libraries: Vec<QuietLibrary>,
    pub selected_lib: String,
    pub folders: Vec<QuietFolder>,
    pub selected_folder: String,
    pub include_highlights: bool,
    pub open_after: bool,
    /// 库下拉菜单展开：Esc 先收菜单，再关内联新建，最后才关弹窗。
    pub lib_menu_open: bool,
    pub new_folder_input: Option<(Entity<InputState>, Subscription)>,
    /// 单篇文章已关联 Quiet：弹窗变为状态卡（打开 / 解除关联），不再新建文档。
    pub linked: Option<crate::api::QuietDoc>,
    /// 关联的文档已失联（被删除或改名）：主操作换成「重新关联」。
    pub lost: bool,
    /// 由「重新关联」进入：导入时允许覆盖旧的关联指针（新建文档后重绑）。
    pub relink: bool,
}

// ---------- 纯状态机（可单测，不依赖 GPUI 上下文） ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EscAction {
    /// 只收起内联新建子文件夹输入框。
    CancelNewFolder,
    /// 只收起库下拉菜单。
    CloseLibMenu,
    /// 导出中：忽略 Esc，绝不关闭弹窗。
    Ignore,
    Close,
}

/// 分层 Esc：先关内联输入 / 库菜单，再关弹窗；导出中一律忽略。
pub(crate) fn esc_action(
    exporting: bool,
    new_folder_open: bool,
    lib_menu_open: bool,
) -> EscAction {
    if exporting {
        EscAction::Ignore
    } else if new_folder_open {
        EscAction::CancelNewFolder
    } else if lib_menu_open {
        EscAction::CloseLibMenu
    } else {
        EscAction::Close
    }
}

/// 导出流程进行中禁止关闭弹窗（X / 遮罩 / Esc 同一判定）。
pub(crate) fn can_close(exporting: bool) -> bool {
    !exporting
}

/// Enter 是否应当提交导出：
/// - 导出中 / 内联新建目录未收口 → 一律不提交；
/// - `Cmd/Ctrl+Enter` 总是提交；
/// - 裸 Enter 只在没有输入框持有焦点时提交，避免搜索框/输入法选词被误触发。
pub(crate) fn enter_submits(
    cmd: bool,
    input_focused: bool,
    exporting: bool,
    new_folder_open: bool,
) -> bool {
    if exporting || new_folder_open {
        return false;
    }
    cmd || !input_focused
}

pub(crate) fn normalize_query(q: &str) -> String {
    q.trim().to_lowercase()
}

/// 只保留可用的库；不可用库仍渲染成禁用态，但不参与默认选择。
pub(crate) fn pick_default_library(
    libs: &[QuietLibrary],
    preferred: Option<&str>,
) -> Option<String> {
    if let Some(pref) = preferred.map(str::trim).filter(|s| !s.is_empty()) {
        if libs.iter().any(|l| l.name == pref && l.available) {
            return Some(pref.to_string());
        }
    }
    libs.iter()
        .find(|l| l.available)
        .map(|l| l.name.clone())
}

/// 切换库：同步 `selected_lib`，清空陈旧报错与旧目录树，把选中目标落到新库根。
///
/// `selected_lib` 必须一起切换，否则 `handle_quiet_folders` 会认为回包属于旧库而丢弃，
/// 目录列表将永远停在加载态。
pub(crate) fn begin_library_switch(
    error: &mut Option<String>,
    folders: &mut Vec<QuietFolder>,
    loading_folders: &mut bool,
    selected_lib: &mut String,
    selected_folder: &mut String,
    library: &str,
) {
    *error = None;
    folders.clear();
    *loading_folders = true;
    *selected_lib = library.to_string();
    *selected_folder = library.to_string();
}

/// 纯图条目：隐藏不适用的高亮开关与 `.xml` 兜底，避免必报错的入口。
pub(crate) fn selection_all_images(kinds: &[ItemKind]) -> bool {
    !kinds.is_empty() && kinds.iter().all(|k| *k == ItemKind::Image)
}

pub(crate) fn show_highlight_option(kinds: &[ItemKind]) -> bool {
    !selection_all_images(kinds)
}

/// 旧版 `.xml` 兜底只对「单篇文章」保留。
pub(crate) fn show_xml_fallback(ids_len: usize, kinds: &[ItemKind]) -> bool {
    ids_len == 1 && !selection_all_images(kinds)
}

pub(crate) fn count_kinds(kinds: &[ItemKind]) -> (usize, usize) {
    let articles = kinds.iter().filter(|k| **k == ItemKind::Article).count();
    (articles, kinds.len() - articles)
}

/// 批量导出的条目统计徽章文案。
pub(crate) fn batch_summary(kinds: &[ItemKind]) -> String {
    let (articles, images) = count_kinds(kinds);
    let mut parts: Vec<String> = Vec::new();
    if articles > 0 {
        parts.push(format!("{articles} 篇剪藏"));
    }
    if images > 0 {
        parts.push(format!("{images} 张图片"));
    }
    if parts.is_empty() {
        return "已选 0 项".to_string();
    }
    format!("已选 {}", parts.join(" · "))
}

pub(crate) fn relative_folder<'a>(lib: &str, path: &'a str) -> &'a str {
    path.strip_prefix(&format!("{lib}/")).unwrap_or(path)
}

/// 库根目录行是否命中搜索词。
pub(crate) fn root_matches(lib: &str, query: &str) -> bool {
    let q = normalize_query(query);
    q.is_empty() || lib.to_lowercase().contains(&q)
}

/// 保持原顺序返回命中的文件夹下标（搜索为空时全量）。
pub(crate) fn filtered_folder_indices(
    folders: &[QuietFolder],
    lib: &str,
    query: &str,
) -> Vec<usize> {
    let q = normalize_query(query);
    let prefix = format!("{lib}/");
    folders
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            if q.is_empty() {
                return true;
            }
            let rel = f.path.strip_prefix(&prefix).unwrap_or(&f.path);
            f.path.to_lowercase().contains(&q)
                || f.title.to_lowercase().contains(&q)
                || rel.to_lowercase().contains(&q)
        })
        .map(|(i, _)| i)
        .collect()
}

// ---------- 同源小部件 ----------

fn quiet_button(
    p: &Palette,
    key: &str,
    label: &str,
    primary: bool,
    hover: f32,
) -> Stateful<Div> {
    text_button(
        p,
        key,
        if primary {
            TextButtonKind::Primary
        } else {
            TextButtonKind::Secondary
        },
        hover,
    )
    .cursor_pointer()
    .child(label.to_string())
}

#[allow(clippy::too_many_arguments)]
fn folder_row(
    p: &Palette,
    key: &str,
    label: &str,
    indent: f32,
    active: bool,
    hover: f32,
    root: bool,
    locked: bool,
) -> Stateful<Div> {
    h_flex()
        .id(key.to_string())
        .h(px(FOLDER_ROW_H))
        .flex_shrink_0()
        .pl(px(indent))
        .pr(px(8.))
        .gap(px(6.))
        .rounded(px(crate::palette::concentric_radius(RADIUS_CARD, 4.)))
        .bg(if active {
            p.accent_soft
        } else {
            alpha_mul(p.hover, hover)
        })
        .items_center()
        .when(!locked, |d| d.cursor_pointer())
        .child(icon_el(
            if root { IconName::Folders } else { IconName::Folder },
            13.,
            if active { p.accent } else { p.text_secondary },
        ))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.5))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                // 设计稿：选中行只让淡蓝底表达状态，文字保持主色。
                .text_color(p.text)
                .child(label.to_string()),
        )
        .when(active, |d| d.child(icon_el(IconName::Check, 13., p.accent)))
}

/// 导出内容行右侧的弱化信息：来源域名 · 类型 · 预计阅读时间（均为真实字段）。
fn source_label(url: Option<&str>, kind: ItemKind, reading_min: u32) -> String {
    let host = url.and_then(source_host);
    let kind_label = if kind == ItemKind::Article {
        "文章"
    } else {
        "图片"
    };
    let minutes = reading_min > 0 && kind == ItemKind::Article;
    match (host, minutes) {
        (Some(host), true) => format!("{host} · {kind_label} · 约 {reading_min} 分钟"),
        (Some(host), false) => format!("{host} · {kind_label}"),
        (None, true) => format!("{kind_label} · 约 {reading_min} 分钟"),
        (None, false) => kind_label.to_string(),
    }
}

fn source_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split('/').next()?.trim();
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?.trim();
    (!host.is_empty() && host.contains('.')).then(|| host.to_string())
}

impl AppView {
    pub fn open_quiet_export_dialog(
        &mut self,
        ids: Vec<ItemId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        // 导出前先把阅读器里未按回车的批注草稿落盘，后续读库才会带上它。
        self.flush_highlight_note(cx);
        let default_title = if ids.len() == 1 {
            self.clip_reader
                .as_ref()
                .filter(|c| c.id == ids[0])
                .and_then(|c| c.item.as_ref())
                .map(|i| i.title.clone())
                .or_else(|| {
                    self.items
                        .iter()
                        .find(|i| i.id == ids[0])
                        .map(|i| i.title.clone())
                })
                .unwrap_or_else(|| "未命名剪藏".to_string())
        } else {
            format!("批量导出 {} 条", ids.len())
        };

        let title_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("文档标题");
            st.set_value(default_title, window, cx);
            st
        });
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("筛选 Quiet 文件夹（支持关键词）…"));
        let title_sub = cx.subscribe_in(&title_input, window, |this, _ent, ev: &InputEvent, _, cx| {
            let focused = match ev {
                InputEvent::Focus => true,
                InputEvent::Blur => false,
                _ => return,
            };
            if let Some(q) = &mut this.quiet_dialog {
                q.title_focused = focused;
            }
            cx.notify();
        });
        let search_sub = cx.subscribe_in(&search_input, window, |this, ent, ev: &InputEvent, _, cx| {
            let Some(q) = &mut this.quiet_dialog else {
                return;
            };
            match ev {
                InputEvent::Change => {
                    // 导出途中不接受筛选词变更，避免视觉上与已提交任务不一致。
                    if !q.exporting {
                        q.search_text = ent.read(cx).value().to_string();
                    }
                }
                InputEvent::Focus => q.search_focused = true,
                InputEvent::Blur => q.search_focused = false,
                _ => return,
            }
            cx.notify();
        });

        self.quiet_dialog = Some(QuietExportDialog {
            ids: ids.clone(),
            title_input,
            search_input,
            search_text: String::new(),
            title_focused: false,
            search_focused: false,
            _subs: vec![title_sub, search_sub],
            cli_bin: crate::quiet_cli::find_quiet_bin(),
            loading_libs: true,
            loading_folders: false,
            exporting: false,
            creating_folder: false,
            error: None,
            libraries: Vec::new(),
            selected_lib: self.settings.quiet_library.clone().unwrap_or_default(),
            folders: Vec::new(),
            selected_folder: self.settings.quiet_folder.clone().unwrap_or_default(),
            include_highlights: self.settings.quiet_include_highlights,
            open_after: true,
            lib_menu_open: false,
            new_folder_input: None,
            linked: None,
            lost: false,
            relink: false,
        });
        // 单篇「已关联」文章：直接进状态卡，不需要库列表；失联状态显示「重新关联」。
        if ids.len() == 1 {
            let item = self
                .clip_reader
                .as_ref()
                .filter(|clip| clip.item.as_ref().is_some_and(|i| i.id == ids[0]))
                .and_then(|clip| clip.item.as_ref())
                .or_else(|| self.sel_item.as_ref().filter(|(id, _, _)| *id == ids[0]).map(|(_, item, _)| item))
                .or_else(|| self.sel_items.iter().find(|item| item.id == ids[0]));
            if let Some(item) = item {
                if let Some(doc) = item.quiet_doc.clone() {
                    if let Some(q) = &mut self.quiet_dialog {
                        q.linked = Some(doc);
                        q.lost = self.quiet_lost.contains(&ids[0]);
                        q.loading_libs = false;
                    }
                    cx.notify();
                    return;
                }
            }
        }
        self.bg.send(Job::QuietLoadLibraries);
        cx.notify();
    }

    /// 失联后重新关联：把状态卡切回普通导出表单（新建文档并重建关联）。
    pub fn begin_quiet_relink(&mut self, cx: &mut Context<Self>) {
        let send = {
            let Some(q) = &mut self.quiet_dialog else {
                return;
            };
            q.linked = None;
            q.lost = false;
            q.relink = true;
            q.error = None;
            q.libraries.clear();
            q.folders.clear();
            q.cli_bin = crate::quiet_cli::find_quiet_bin();
            q.loading_libs = q.cli_bin.is_some();
            if q.cli_bin.is_none() {
                q.error = Some(CLI_MISSING_HELP.to_string());
                false
            } else {
                true
            }
        };
        if send {
            self.bg.send(Job::QuietLoadLibraries);
        }
        cx.notify();
    }

    /// 在 Quiet 中打开已关联文档。
    pub fn open_linked_quiet_doc(&mut self, cx: &mut Context<Self>) {
        let Some(q) = &self.quiet_dialog else {
            return;
        };
        let (Some(bin), Some(doc)) = (q.cli_bin.clone(), q.linked.clone()) else {
            return;
        };
        let (library, path) = crate::bg::quiet_doc_cli_args(&doc);
        self.bg.send(Job::QuietOpenDoc {
            bin,
            library,
            doc: path,
        });
        cx.notify();
    }

    /// 解除关联：保留 Quiet 文档与已存版本，只清掉条目上的指针。
    pub fn unlink_quiet_doc(&mut self, cx: &mut Context<Self>) {
        let Some(q) = &self.quiet_dialog else {
            return;
        };
        let Some(id) = q.ids.first().cloned() else {
            return;
        };
        self.bg.send(Job::QuietUnlink { id });
        self.quiet_dialog = None;
        cx.notify();
    }

    /// 关闭弹窗：导出进行中被拦截（X / 遮罩 / Esc 共用）。
    pub fn close_quiet_export_dialog(&mut self) {
        let exporting = self
            .quiet_dialog
            .as_ref()
            .map(|q| q.exporting)
            .unwrap_or(false);
        if !can_close(exporting) {
            return;
        }
        self.quiet_dialog = None;
        #[cfg(feature = "devtools")]
        {
            let rects = &self.devtools_hub.rects;
            for slot in [
                &rects.quiet_dialog,
                &rects.quiet_lib_select,
                &rects.quiet_search,
                &rects.quiet_new_folder,
                &rects.quiet_folder_list,
                &rects.quiet_opt_hl,
                &rects.quiet_opt_open,
                &rects.quiet_submit,
                &rects.quiet_cancel,
                &rects.quiet_xml,
                &rects.quiet_close,
            ] {
                slot.set(None);
            }
        }
    }

    /// 分层键盘处理：`escape` 关内联输入 / 关弹窗；`enter` 按 `enter_submits` 规则提交。
    /// 返回 `true` 表示按键已被弹窗消费（捕获阶段据此停掉冒泡）。
    pub fn handle_quiet_dialog_key(
        &mut self,
        key: &str,
        cmd: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((exporting, new_folder_open, lib_menu_open, input_focused)) =
            self.quiet_dialog.as_ref().map(|q| {
                (
                    q.exporting,
                    q.new_folder_input.is_some(),
                    q.lib_menu_open,
                    q.title_focused || q.search_focused,
                )
            })
        else {
            return false;
        };
        match key {
            "escape" => {
                match esc_action(exporting, new_folder_open, lib_menu_open) {
                    EscAction::Ignore => {}
                    EscAction::CancelNewFolder => self.cancel_quiet_new_folder(),
                    EscAction::CloseLibMenu => {
                        if let Some(q) = &mut self.quiet_dialog {
                            q.lib_menu_open = false;
                        }
                    }
                    EscAction::Close => self.close_quiet_export_dialog(),
                }
                cx.notify();
                true
            }
            "enter" => {
                if enter_submits(cmd, input_focused, exporting, new_folder_open) {
                    self.submit_quiet_export(window, cx);
                    true
                } else {
                    // 交给输入框自己处理（中文输入法选词、内联新建目录的 Enter）。
                    false
                }
            }
            _ => false,
        }
    }

    pub(crate) fn quiet_selection_kinds(&self) -> Vec<ItemKind> {
        let Some(q) = &self.quiet_dialog else {
            return Vec::new();
        };
        q.ids
            .iter()
            .map(|id| {
                self.items
                    .iter()
                    .find(|i| &i.id == id)
                    .map(|i| i.kind)
                    .unwrap_or(ItemKind::Article)
            })
            .collect()
    }

    pub fn handle_quiet_libraries(
        &mut self,
        result: std::result::Result<(PathBuf, Vec<QuietLibrary>), String>,
    ) {
        let Some(q) = &mut self.quiet_dialog else {
            return;
        };
        q.loading_libs = false;
        match result {
            Ok((bin, libs)) => {
                q.cli_bin = Some(bin.clone());
                q.libraries = libs.clone();
                if libs.is_empty() {
                    q.error = Some("Quiet 当前没有打开任何库，请先在 Quiet 里添加文件夹。".into());
                    return;
                }
                let Some(chosen) =
                    pick_default_library(&libs, Some(q.selected_lib.as_str()))
                else {
                    q.error = Some(
                        "Quiet 的库目录当前都不可用（可能已被移动或删除），请先在 Quiet 里确认库位置。"
                            .into(),
                    );
                    return;
                };
                q.selected_lib = chosen.clone();
                if !q.selected_folder.starts_with(&format!("{chosen}/"))
                    && q.selected_folder != chosen
                {
                    q.selected_folder = chosen.clone();
                }
                q.error = None;
                q.loading_folders = true;
                self.bg.send(Job::QuietLoadFolders {
                    bin,
                    library: chosen,
                });
            }
            Err(e) => {
                // CLI 探测失败：再探一次 PATH，决定是「未安装」引导还是库读取错误。
                q.cli_bin = crate::quiet_cli::find_quiet_bin();
                q.error = Some(e);
            }
        }
    }

    pub fn handle_quiet_folders(
        &mut self,
        library: String,
        result: std::result::Result<Vec<QuietFolder>, String>,
    ) {
        let Some(q) = &mut self.quiet_dialog else {
            return;
        };
        if q.selected_lib != library {
            return;
        }
        q.loading_folders = false;
        match result {
            Ok(folders) => {
                let valid = q.selected_folder == library
                    || folders.iter().any(|f| f.path == q.selected_folder);
                if !valid {
                    q.selected_folder = library;
                }
                q.folders = folders;
            }
            Err(e) => {
                q.error = Some(e);
            }
        }
    }

    pub fn handle_quiet_folder_created(
        &mut self,
        library: String,
        result: std::result::Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut reload: Option<(PathBuf, String)> = None;
        let mut clear_search = false;
        {
            let Some(q) = &mut self.quiet_dialog else {
                return;
            };
            q.creating_folder = false;
            match result {
                Ok(created_path) => {
                    q.new_folder_input = None;
                    q.error = None;
                    q.selected_folder = created_path;
                    // 新建目录必须立刻可见：清空搜索词后重新拉取目录树。
                    q.search_text.clear();
                    clear_search = true;
                    if let Some(bin) = q.cli_bin.clone() {
                        q.loading_folders = true;
                        reload = Some((bin, library));
                    }
                }
                Err(e) => {
                    // 保留输入框，用户可直接改名重试。
                    q.error = Some(e);
                }
            }
        }
        if let Some((bin, library)) = reload {
            self.bg.send(Job::QuietLoadFolders { bin, library });
        }
        if clear_search {
            if let Some(q) = &self.quiet_dialog {
                let input = q.search_input.clone();
                input.update(cx, |st, cx| st.set_value("", window, cx));
            }
        }
        cx.notify();
    }

    pub fn handle_quiet_cli_done(&mut self, result: std::result::Result<String, String>) {
        match result {
            Ok(msg) => {
                if let Some(q) = &self.quiet_dialog {
                    self.settings.quiet_library = Some(q.selected_lib.clone());
                    self.settings.quiet_folder = Some(q.selected_folder.clone());
                    // 重新关联成功：清掉运行时失联标记，提示条与状态卡立即恢复。
                    if q.ids.len() == 1 {
                        self.quiet_lost.remove(&q.ids[0]);
                    }
                    self.save_preferences();
                }
                self.quiet_dialog = None;
                self.show_notice(msg);
            }
            Err(e) => {
                if let Some(q) = &mut self.quiet_dialog {
                    q.exporting = false;
                    q.error = Some(e);
                } else {
                    // 弹窗已关闭也绝不静默吞错：持久通知卡 + 直达「连接」设置。
                    self.notify_important(
                        "quiet-cli-export",
                        "导出到 Quiet 失败",
                        e,
                        true,
                        Some(crate::ui::notifications::NoticeAction::OpenConnections),
                    );
                }
            }
        }
    }

    fn start_quiet_new_folder_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("新子文件夹名，Enter 创建"));
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let sub = cx.subscribe_in(&input, window, |this, ent, ev: &InputEvent, _, cx| {
            if !matches!(ev, InputEvent::PressEnter { .. }) {
                return;
            }
            let name = ent.read(cx).value().trim().to_string();
            if name.is_empty() {
                return;
            }
            let job = this.quiet_dialog.as_mut().and_then(|q| {
                if q.exporting || q.creating_folder {
                    return None;
                }
                let bin = q.cli_bin.clone()?;
                q.creating_folder = true;
                q.error = None;
                Some(Job::QuietCreateFolder {
                    bin,
                    library: q.selected_lib.clone(),
                    parent_in: q.selected_folder.clone(),
                    name,
                })
            });
            if let Some(j) = job {
                this.bg.send(j);
                cx.notify();
            }
        });
        if let Some(q) = &mut self.quiet_dialog {
            q.new_folder_input = Some((input, sub));
            q.creating_folder = false;
            q.lib_menu_open = false;
            q.error = None;
        }
        cx.notify();
    }

    pub fn cancel_quiet_new_folder(&mut self) {
        if let Some(q) = &mut self.quiet_dialog {
            q.new_folder_input = None;
            q.creating_folder = false;
        }
    }

    /// 内联「确认」：与 Enter 同一条创建路径，共用 `creating_folder` 并发锁。
    pub fn submit_quiet_new_folder(&mut self, cx: &mut Context<Self>) {
        let name = self.quiet_dialog.as_ref().and_then(|q| {
            let (input, _) = q.new_folder_input.as_ref()?;
            Some(input.read(cx).value().trim().to_string())
        });
        let Some(name) = name.filter(|n| !n.is_empty()) else {
            return;
        };
        let job = self.quiet_dialog.as_mut().and_then(|q| {
            if q.exporting || q.creating_folder {
                return None;
            }
            let bin = q.cli_bin.clone()?;
            q.creating_folder = true;
            q.error = None;
            Some(Job::QuietCreateFolder {
                bin,
                library: q.selected_lib.clone(),
                parent_in: q.selected_folder.clone(),
                name,
            })
        });
        if let Some(j) = job {
            self.bg.send(j);
            cx.notify();
        }
    }

    /// 统一的导出提交入口（主按钮 / Enter / Cmd+Enter）。
    pub fn submit_quiet_export(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.flush_highlight_note(cx);
        let kinds = self.quiet_selection_kinds();
        let all_images = selection_all_images(&kinds);
        let title_val = self
            .quiet_dialog
            .as_ref()
            .map(|qd| qd.title_input.read(cx).value().to_string());
        let job = self.quiet_dialog.as_mut().and_then(|qd| {
            // 已关联状态卡没有「导出」动作，Enter 绝不能误建第二篇文档。
            if qd.linked.is_some() {
                return None;
            }
            if qd.exporting
                || qd.creating_folder
                || qd.new_folder_input.is_some()
                || qd.loading_libs
                || qd.loading_folders
            {
                return None;
            }
            let bin = qd.cli_bin.clone()?;
            if qd.selected_folder.is_empty() {
                return None;
            }
            qd.exporting = true;
            qd.error = None;
            Some(Job::QuietCliImport {
                bin,
                ids: qd.ids.clone(),
                target_in: qd.selected_folder.clone(),
                title_override: if qd.ids.len() == 1 { title_val } else { None },
                include_highlights: qd.include_highlights && !all_images,
                open_after: qd.open_after,
                library_root: qd
                    .libraries
                    .iter()
                    .find(|l| l.name == qd.selected_lib)
                    .map(|l| PathBuf::from(&l.path))
                    .filter(|p| !p.as_os_str().is_empty()),
                // 生产路径不传 --library：target_in 自带顶层库名，单库模式会找不到目录。
                cli_library: None,
                relink: qd.relink,
            })
        });
        if let Some(j) = job {
            self.bg.send(j);
            cx.notify();
        }
    }

    /// 切换 Quiet 库：与旧药丸点击同一条真实切库路径，并收起下拉与内联新建。
    fn select_quiet_library(&mut self, name: String, cx: &mut Context<Self>) {
        let job = self.quiet_dialog.as_mut().and_then(|qd| {
            qd.lib_menu_open = false;
            if qd.exporting || qd.selected_lib == name {
                return None;
            }
            begin_library_switch(
                &mut qd.error,
                &mut qd.folders,
                &mut qd.loading_folders,
                &mut qd.selected_lib,
                &mut qd.selected_folder,
                &name,
            );
            // 切库会换掉父目录上下文：未提交的内联新建一并收口。
            qd.new_folder_input = None;
            qd.creating_folder = false;
            qd.cli_bin.clone().map(|bin| Job::QuietLoadFolders {
                bin,
                library: name.clone(),
            })
        });
        if let Some(job) = job {
            self.bg.send(job);
        }
        cx.notify();
    }

    /// 库下拉菜单：绝对定位覆盖搜索行与列表，选中项用淡蓝底 + 勾选。
    fn render_quiet_library_menu(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(q) = self.quiet_dialog.as_ref() else {
            return div();
        };
        let p = self.palette;
        let libraries = q.libraries.clone();
        let selected_lib = q.selected_lib.clone();
        let exporting = q.exporting;

        let menu = v_flex()
            .absolute()
            .top(px(LIB_MENU_TOP))
            .left_0()
            .right_0()
            .rounded(px(RADIUS_CONTROL))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark));
        let mut menu_list = v_flex()
            .p(px(4.))
            .gap(px(2.))
            .max_h(px(220.))
            .overflow_y_scrollbar();

        for lib in &libraries {
            let name = lib.name.clone();
            let available = lib.available;
            let active = name == selected_lib;
            let key = format!("qd:lib-menu:{name}");
            let hover = self.hover_value(&key);
            let mut row = h_flex()
                .id(key.clone())
                .h(px(30.))
                .px(px(8.))
                .gap(px(6.))
                .rounded(px(RADIUS_CHIP))
                .bg(if active {
                    p.accent_soft
                } else {
                    alpha_mul(p.hover, hover)
                })
                .items_center()
                .text_size(px(12.5))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if available { p.text } else { p.text_tertiary })
                .child(icon_el(
                    IconName::Folder,
                    13.,
                    if active {
                        p.accent
                    } else if available {
                        p.text_secondary
                    } else {
                        p.text_tertiary
                    },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(name.clone()),
                )
                .when(lib.is_default, |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(10.5))
                            .text_color(p.text_tertiary)
                            .child("默认"),
                    )
                })
                .when(!available, |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(10.5))
                            .text_color(p.text_tertiary)
                            .child("目录不可用"),
                    )
                })
                .when(active, |d| d.child(icon_el(IconName::Check, 12., p.accent)));

            if available && !exporting {
                let key2 = key.clone();
                row = row
                    .cursor_pointer()
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key2, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select_quiet_library(name.clone(), cx);
                    }));
            }
            menu_list = menu_list.child(row);
        }
        menu.child(menu_list)
    }

    // ---------- 目标库与文件夹卡 ----------

    fn render_quiet_target_card(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let q = self.quiet_dialog.as_ref()?;
        let p = self.palette;
        let amber = hsla(38. / 360., 0.85, 0.50, 1.);
        let loading_libs = q.loading_libs;
        let loading_folders = q.loading_folders;
        let has_cli = q.cli_bin.is_some();
        let exporting = q.exporting;
        let creating = q.creating_folder;
        let libraries = q.libraries.clone();
        let selected_lib = q.selected_lib.clone();
        let selected_folder = q.selected_folder.clone();
        let folders = q.folders.clone();
        let search_input = q.search_input.clone();
        let search_text = q.search_text.clone();
        let search_kw = normalize_query(&q.search_text);
        let new_folder_inp = q.new_folder_input.as_ref().map(|(i, _)| i.clone());
        let lib_menu_open = q.lib_menu_open;

        let card = || {
            v_flex()
                .flex_shrink_0()
                .rounded(px(RADIUS_CARD))
                .bg(p.subtle)
                .border_1()
                .border_color(p.divider)
                .p(px(11.))
                .gap(px(8.))
        };

        // ---- CLI 缺失：按平台给准确引导 + 一键重测 / 去设置 ----
        if !has_cli && !loading_libs {
            let retry_h = self.hover_value("qd:retry");
            let open_h = self.hover_value("qd:open-settings");
            return Some(
                card()
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .items_start()
                            .child(icon_el(IconName::CircleAlert, 15., amber))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap(px(5.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text)
                                            .child("未检测到 Quiet 命令行"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .line_height(relative(1.5))
                                            .text_color(p.text_tertiary)
                                            .child(CLI_MISSING_HELP),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                quiet_button(&p, "qd:retry", "重新检测", false, retry_h)
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target("qd:retry", if *h { 1. } else { 0. });
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        if let Some(q) = &mut this.quiet_dialog {
                                            q.loading_libs = true;
                                            q.error = None;
                                            q.libraries.clear();
                                            q.folders.clear();
                                        }
                                        this.bg.send(Job::QuietLoadLibraries);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                quiet_button(&p, "qd:open-settings", "前往设置 → 连接", true, open_h)
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "qd:open-settings",
                                            if *h { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.close_quiet_export_dialog();
                                        this.open_settings(
                                            crate::ui::settings_modal::SettingsTab::Connections,
                                            cx,
                                        );
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }

        let mut section = v_flex().relative().flex_shrink_0().gap(px(8.));
        section = section.child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_tertiary)
                .child("目标位置"),
        );

        // 库选择：一行下拉，替代旧的彩色药丸与蓝色目标徽章。
        let selected_meta = libraries.iter().find(|l| l.name == selected_lib);
        let selected_default = selected_meta.map(|l| l.is_default).unwrap_or(false);
        let selected_available = selected_meta.map(|l| l.available).unwrap_or(true);
        let lib_hover = self.hover_value("qd:lib-select");
        let lib_label = if loading_libs {
            "正在连接 Quiet 命令行…".to_string()
        } else if selected_lib.is_empty() {
            "选择 Quiet 库".to_string()
        } else {
            selected_lib.clone()
        };
        let select = h_flex()
            .id("qd:lib-select")
            .relative()
            .h(px(32.))
            .w_full()
            .px(px(10.))
            .gap(px(7.))
            .rounded(px(RADIUS_CONTROL))
            .bg(if lib_hover > 0.01 {
                alpha_mul(p.hover, lib_hover)
            } else {
                p.canvas
            })
            .border_1()
            .border_color(p.border)
            .items_center()
            .when(!exporting && !loading_libs && !libraries.is_empty(), |d| {
                d.cursor_pointer()
            })
            .child(icon_el(IconName::Folder, 13., p.text_secondary))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if selected_available && !loading_libs {
                        p.text
                    } else {
                        p.text_tertiary
                    })
                    .child(lib_label),
            )
            .when(!loading_libs && selected_default, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(p.text_tertiary)
                        .child("默认库"),
                )
            })
            .when(!loading_libs && !selected_available, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(p.text_tertiary)
                        .child("目录不可用"),
                )
            })
            .child(icon_el(IconName::ChevronDown, 12., p.text_tertiary))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("qd:lib-select", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .when(!exporting && !loading_libs && !libraries.is_empty(), |d| {
                d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(qd) = &mut this.quiet_dialog {
                        if qd.exporting {
                            return;
                        }
                        qd.lib_menu_open = !qd.lib_menu_open;
                    }
                    cx.notify();
                }))
            });
        #[cfg(feature = "devtools")]
        let select = select.child(crate::devtools::rect_probe(
            self.devtools_hub.rects.quiet_lib_select.clone(),
        ));
        section = section.child(select);

        if loading_libs {
            section = section.child(
                v_flex()
                    .w_full()
                    .h(px(FOLDER_LIST_H))
                    .rounded(px(RADIUS_CARD))
                    .bg(p.canvas)
                    .border_1()
                    .border_color(p.divider)
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(icon_el(IconName::LoaderCircle, 15., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_tertiary)
                            .child("正在连接 Quiet 命令行…"),
                    ),
            );
            return Some(section);
        }

        // 搜索 + 新建子文件夹
        let new_hover = self.hover_value("qd:new-folder");
        let clear_hover = self.hover_value("qd:search-clear");
        let mut search_row = h_flex()
            .relative()
            .h(px(32.))
            .px(px(9.))
            .gap(px(6.))
            .rounded(px(RADIUS_CONTROL))
            .bg(p.canvas)
            .border_1()
            .border_color(p.border)
            .items_center()
            .child(icon_el(IconName::Search, 13., p.text_tertiary));
        #[cfg(feature = "devtools")]
        {
            search_row = search_row.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_search.clone(),
            ));
        }
        if exporting {
            let empty = search_text.trim().is_empty();
            let shown = if empty {
                "筛选 Quiet 文件夹（支持关键词）…".to_string()
            } else {
                search_text.clone()
            };
            search_row = search_row.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .child(
                        div()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(12.5))
                            .text_color(if empty { p.text_tertiary } else { p.text_secondary })
                            .child(shown),
                    ),
            );
        } else {
            search_row = search_row.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(Input::new(&search_input).appearance(false)),
            );
        }
        if !search_kw.is_empty() && !exporting {
            search_row = search_row.child(
                div()
                    .id("qd:search-clear")
                    .w(px(20.))
                    .h(px(20.))
                    .rounded(px(RADIUS_CHIP))
                    .bg(alpha_mul(p.hover, clear_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::X, 11., p.text_tertiary))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qd:search-clear", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        if let Some(q) = &mut this.quiet_dialog {
                            if q.exporting {
                                return;
                            }
                            q.search_text.clear();
                            let input = q.search_input.clone();
                            input.update(cx, |st, cx| st.set_value("", window, cx));
                        }
                        cx.notify();
                    })),
            );
        }
        let mut new_btn = div()
            .id("qd:new-folder")
            .relative()
            .flex_shrink_0()
            .h(px(32.))
            .px(px(10.))
            .gap(px(5.))
            .rounded(px(RADIUS_CONTROL))
            .bg(alpha_mul(p.hover, new_hover))
            .flex()
            .items_center()
            .text_size(px(12.))
            .text_color(if exporting {
                p.text_tertiary
            } else {
                p.text_secondary
            })
            .child(icon_el(IconName::FolderPlus, 13., p.text_secondary))
            .child("新建子文件夹")
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("qd:new-folder", if *h { 1. } else { 0. });
                cx.notify();
            }));
        #[cfg(feature = "devtools")]
        {
            new_btn = new_btn.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_new_folder.clone(),
            ));
        }
        if !exporting && new_folder_inp.is_none() {
            new_btn = new_btn.cursor_pointer().on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| {
                    this.start_quiet_new_folder_input(window, cx);
                },
            ));
        }
        section = section.child(
            h_flex()
                .justify_between()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().min_w(px(0.)).child(search_row))
                .child(new_btn),
        );

        // 内联新建子文件夹：明确父目录上下文 + 确认 / 取消
        if let Some(nf_inp) = new_folder_inp {
            let parent_ctx = if selected_folder.is_empty() || selected_folder == selected_lib {
                "在库根目录新建子文件夹".to_string()
            } else {
                format!(
                    "在「{}」下新建子文件夹",
                    relative_folder(&selected_lib, &selected_folder)
                )
            };
            let confirm_h = self.hover_value("qd:nf-confirm");
            let cancel_h = self.hover_value("qd:nf-cancel");
            let confirm_label = if creating { "创建中…" } else { "确认" };
            // 内联新建是次级流程：确认/取消保持中性按钮，主操作只留给底部「导出到 Quiet」。
            let mut confirm = quiet_button(&p, "qd:nf-confirm", confirm_label, false, confirm_h);
            if !creating && !exporting {
                confirm = confirm
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qd:nf-confirm", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.submit_quiet_new_folder(cx);
                    }));
            } else {
                confirm = confirm
                    .bg(p.hover)
                    .border_color(p.border)
                    .text_color(p.text_tertiary);
            }
            section = section.child(
                v_flex()
                    .w_full()
                    .gap(px(8.))
                    .p(px(10.))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(p.canvas)
                    .border_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(parent_ctx),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .items_center()
                            .child(div().flex_1().min_w(px(0.)).child(Input::new(&nf_inp).small()))
                            .child(confirm.h(px(28.)).px(px(11.)))
                            .child(
                                quiet_button(&p, "qd:nf-cancel", "取消", false, cancel_h)
                                    .h(px(28.))
                                    .px(px(11.))
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "qd:nf-cancel",
                                            if *h { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        if this
                                            .quiet_dialog
                                            .as_ref()
                                            .is_some_and(|q| q.exporting)
                                        {
                                            return;
                                        }
                                        this.cancel_quiet_new_folder();
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }

        // 目录列表（外框 CADR 12 + 4px 内衬 → 行 8px 同心圆角）
        let indices = filtered_folder_indices(&folders, &selected_lib, &search_kw);
        let root_visible = root_matches(&selected_lib, &search_kw);
        let row_count = indices.len() + usize::from(root_visible);

        if loading_folders {
            let loading = v_flex()
                .relative()
                .w_full()
                .h(px(FOLDER_LIST_H))
                .rounded(px(RADIUS_CARD))
                .bg(p.canvas)
                .border_1()
                .border_color(p.divider)
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(icon_el(IconName::LoaderCircle, 15., p.text_tertiary))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.text_tertiary)
                        .child("正在读取 Quiet 文件夹…"),
                );
            #[cfg(feature = "devtools")]
            let loading = loading.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_folder_list.clone(),
            ));
            section = section.child(loading);
        } else if row_count == 0 {
            let empty_clear_h = self.hover_value("qd:empty-clear");
            let empty = v_flex()
                .relative()
                .w_full()
                .h(px(FOLDER_LIST_H))
                .rounded(px(RADIUS_CARD))
                .bg(p.canvas)
                .border_1()
                .border_color(p.divider)
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(icon_el(IconName::Search, 16., p.text_tertiary))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .child("未找到匹配的文件夹"),
                )
                .child(
                    quiet_button(&p, "qd:empty-clear", "清空筛选", false, empty_clear_h)
                        .h(px(26.))
                        .px(px(10.))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("qd:empty-clear", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            if let Some(q) = &mut this.quiet_dialog {
                                if q.exporting {
                                    return;
                                }
                                q.search_text.clear();
                                let input = q.search_input.clone();
                                input.update(cx, |st, cx| st.set_value("", window, cx));
                            }
                            cx.notify();
                        })),
                );
            #[cfg(feature = "devtools")]
            let empty = empty.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_folder_list.clone(),
            ));
            section = section.child(empty);
        } else {
            let mut list = v_flex()
                .id("qd:folder-list")
                .size_full()
                .p(px(4.))
                .gap(px(2.))
                .overflow_y_scrollbar();

            if root_visible {
                let active = selected_folder == selected_lib;
                let h = self.hover_value("qd:fld:root");
                let lib = selected_lib.clone();
                list = list.child(
                    folder_row(
                        &p,
                        "qd:fld:root",
                        &format!("{lib}（库根目录）"),
                        8.0,
                        active,
                        h,
                        true,
                        exporting,
                    )
                    .on_hover(cx.listener(|this, hov: &bool, _, cx| {
                        this.set_hover_target("qd:fld:root", if *hov { 1. } else { 0. });
                        cx.notify();
                    }))
                    .when(!exporting, |d| {
                        d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(qd) = &mut this.quiet_dialog {
                                if qd.exporting {
                                    return;
                                }
                                qd.selected_folder = lib.clone();
                            }
                            cx.notify();
                        }))
                    }),
                );
            }

            for ix in indices {
                let f = &folders[ix];
                let fpath = f.path.clone();
                let active = selected_folder == fpath;
                let indent = if search_kw.is_empty() {
                    8.0 + (f.depth.min(6) as f32) * 14.0
                } else {
                    8.0
                };
                let display = if search_kw.is_empty() {
                    f.title.clone()
                } else {
                    relative_folder(&selected_lib, &f.path).to_string()
                };
                let key = format!("qd:fld:{fpath}");
                let h = self.hover_value(&key);
                let key2 = key.clone();
                list = list.child(
                    folder_row(&p, &key, &display, indent, active, h, false, exporting)
                        .on_hover(cx.listener(move |this, hov: &bool, _, cx| {
                            this.set_hover_target(&key2, if *hov { 1. } else { 0. });
                            cx.notify();
                        }))
                        .when(!exporting, |d| {
                            d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(qd) = &mut this.quiet_dialog {
                                    if qd.exporting {
                                        return;
                                    }
                                    qd.selected_folder = fpath.clone();
                                }
                                cx.notify();
                            }))
                        }),
                );
            }

            let list_box = div()
                .relative()
                .h(px(FOLDER_LIST_H))
                .w_full()
                .rounded(px(RADIUS_CARD))
                .bg(p.canvas)
                .border_1()
                .border_color(p.divider)
                .overflow_hidden()
                .child(list);
            #[cfg(feature = "devtools")]
            let list_box = list_box.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_folder_list.clone(),
            ));
            section = section.child(list_box);
        }

        // 下拉菜单最后渲染：绝对定位覆盖搜索行与列表，保证绘制在最上层。
        if lib_menu_open && !exporting {
            section = section.child(self.render_quiet_library_menu(cx));
        }

        Some(section)
    }

    // ---------- 导出选项卡 ----------

    fn render_quiet_options_card(
        &mut self,
        show_highlights: bool,
        batch: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let q = self.quiet_dialog.as_ref()?;
        let p = self.palette;
        let exporting = q.exporting;
        let include_hl = q.include_highlights;
        let open_after = q.open_after;

        let mut section = v_flex().flex_shrink_0();
        section = section.child(
            div()
                .pb(px(2.))
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_tertiary)
                .child("导出选项"),
        );

        if show_highlights {
            let hl_h = self.hover_value("qd:opt-hl");
            let row = h_flex()
                .id("qd:opt-hl")
                .relative()
                .h(px(34.))
                .justify_between()
                .items_center()
                .gap(px(12.))
                .rounded(px(RADIUS_CONTROL))
                .bg(alpha_mul(p.hover, hl_h))
                .when(!exporting, |d| d.cursor_pointer())
                .child(
                    h_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .items_baseline()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child("附带划词高亮与批注"),
                        )
                        .child(
                            div()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(11.))
                                .text_color(p.text_tertiary)
                                .child("在文首汇总，正文保持原样"),
                        ),
                )
                .child(toggle_switch(&p, include_hl))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qd:opt-hl", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(qd) = &mut this.quiet_dialog {
                        if qd.exporting {
                            return;
                        }
                        qd.include_highlights = !qd.include_highlights;
                    }
                    cx.notify();
                }));
            #[cfg(feature = "devtools")]
            let row = row.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_opt_hl.clone(),
            ));
            section = section.child(row).child(sep(&p));
        }

        let open_h = self.hover_value("qd:opt-open");
        let open_sub = if batch {
            "批量导出时自动打开最后成功的一篇"
        } else {
            "导入完成后自动打开"
        };
        let row = h_flex()
            .id("qd:opt-open")
            .relative()
            .h(px(34.))
            .justify_between()
            .items_center()
            .gap(px(12.))
            .rounded(px(RADIUS_CONTROL))
            .bg(alpha_mul(p.hover, open_h))
            .when(!exporting, |d| d.cursor_pointer())
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .items_baseline()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child("导出后在 Quiet 中打开"),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(open_sub),
                    ),
            )
            .child(toggle_switch(&p, open_after))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("qd:opt-open", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(qd) = &mut this.quiet_dialog {
                    if qd.exporting {
                        return;
                    }
                    qd.open_after = !qd.open_after;
                }
                cx.notify();
            }));
        #[cfg(feature = "devtools")]
        let row = row.child(crate::devtools::rect_probe(
            self.devtools_hub.rects.quiet_opt_open.clone(),
        ));
        section = section.child(row);

        Some(section)
    }

    /// 已关联状态卡：只做「在 Quiet 打开 / 解除关联」；失联时把主操作换成「重新关联」。
    fn render_quiet_linked_dialog(&mut self, doc: crate::api::QuietDoc, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let lost = self
            .quiet_dialog
            .as_ref()
            .map(|q| q.lost)
            .unwrap_or(false);
        let has_cli = self
            .quiet_dialog
            .as_ref()
            .and_then(|q| q.cli_bin.as_ref())
            .is_some();
        let pending = doc.pending.len();
        let amber = hsla(38. / 360., 0.85, 0.50, 1.);

        // ---- 顶栏 ----
        let close_hover = self.hover_value("ql:close");
        let header = h_flex()
            .flex_shrink_0()
            .px(px(24.))
            .pt(px(16.))
            .pb(px(12.))
            .gap(px(12.))
            .items_start()
            .justify_between()
            .border_b_1()
            .border_color(p.divider)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(if lost {
                                "Quiet 文档已失联"
                            } else {
                                "已在 Quiet 中"
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(doc.path.clone()),
                    ),
            )
            .child(
                div()
                    .id("ql:close")
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, close_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::X, 14., p.text_secondary))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("ql:close", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_quiet_export_dialog();
                        cx.notify();
                    })),
            );

        // ---- 状态卡 ----
        let mut body = v_flex()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .px(px(24.))
            .py(px(16.))
            .gap(px(10.));
        if lost {
            body = body.child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_start()
                    .p(px(10.))
                    .rounded(px(RADIUS_CARD))
                    .bg(alpha_mul(p.danger, 0.10))
                    .border_1()
                    .border_color(alpha_mul(p.danger, 0.32))
                    .child(icon_el(IconName::CircleAlert, 14., p.danger))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.5))
                            .line_height(relative(1.5))
                            .text_color(p.danger)
                            .child("Quiet 里的这篇文档已被删除或改名。你可以重新关联一篇新文档，或解除关联。"),
                    ),
            );
        }
        let mut card = v_flex()
            .w_full()
            .rounded(px(RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(12.))
            .gap(px(8.))
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(icon_el(IconName::FolderOpen, 14., p.text_secondary))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child(doc.library.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(if doc.last_synced_at > 0 {
                                format!(
                                    "上次同步 {}",
                                    crate::ui::quiet_versions_modal::fmt_stamp(doc.last_synced_at)
                                )
                            } else {
                                "尚未存档版本".to_string()
                            }),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.5))
                    .text_color(p.text_tertiary)
                    .child(if has_cli {
                        "Quiet 是正文编辑场：在这里修改正文或批注后，Fullfold 启动时会把新版本存档到本条剪藏。"
                    } else {
                        CLI_MISSING_HELP
                    }),
            );
        if pending > 0 {
            card = card.child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(icon_el(IconName::CircleAlert, 12., amber))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(amber)
                            .child(format!("{pending} 条批注待推送，下次启动会重试")),
                    ),
            );
        }
        body = body.child(card);

        // ---- 底栏 ----
        let unlink_hover = self.hover_value("ql:unlink");
        let open_hover = self.hover_value("ql:open");
        let cancel_hover = self.hover_value("ql:cancel");
        let relink_hover = self.hover_value("ql:relink");
        let footer = h_flex()
            .flex_shrink_0()
            .px(px(24.))
            .py(px(12.))
            .border_t_1()
            .border_color(p.divider)
            .justify_between()
            .items_center()
            .gap(px(10.))
            .child(
                quiet_button(&p, "ql:unlink", "解除关联", false, unlink_hover)
                    .text_color(p.danger)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("ql:unlink", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.unlink_quiet_doc(cx);
                    })),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(
                        quiet_button(&p, "ql:cancel", "关闭", false, cancel_hover)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("ql:cancel", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_quiet_export_dialog();
                                cx.notify();
                            })),
                    )
                    .child(if lost {
                        quiet_button(&p, "ql:relink", "重新关联", true, relink_hover)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("ql:relink", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.begin_quiet_relink(cx);
                            }))
                    } else {
                        let open = quiet_button(&p, "ql:open", "在 Quiet 打开", true, open_hover)
                            .when(!has_cli, |d| {
                                d.bg(p.hover).border_color(p.hover).text_color(p.text_tertiary)
                            })
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("ql:open", if *h { 1. } else { 0. });
                                cx.notify();
                            }));
                        if has_cli {
                            open.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.open_linked_quiet_doc(cx);
                                this.close_quiet_export_dialog();
                                cx.notify();
                            }))
                        } else {
                            open
                        }
                    }),
            );

        // ---- 壳层 ----
        let shell_w = 560.0_f32.min((self.viewport_w - 32.0).max(320.0));
        let shell_h = (self.viewport_h - 48.0).clamp(300.0, 380.0);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.close_quiet_export_dialog();
                    cx.notify();
                }),
            )
            .child(div().absolute().inset_0().bg(hsla(0., 0., 0.04, 0.48)))
            .child(
                v_flex()
                    .relative()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .child(
                        v_flex()
                            .relative()
                            .w(px(shell_w))
                            .h(px(shell_h))
                            .rounded(px(RADIUS_DIALOG))
                            .overflow_hidden()
                            .bg(p.raised)
                            .border_1()
                            .border_color(p.border)
                            .shadow(popup_shadow(p.is_dark))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_move(|_, _, cx| cx.stop_propagation())
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .capture_key_down(cx.listener(
                                |this, ev: &KeyDownEvent, _, cx| {
                                    if ev.keystroke.key == "escape" {
                                        this.close_quiet_export_dialog();
                                        cx.stop_propagation();
                                        cx.notify();
                                    }
                                },
                            ))
                            .child(header)
                            .child(body)
                            .child(footer),
                    ),
            )
    }

    pub fn render_quiet_export_dialog(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        // 已关联：状态卡（在 Quiet 打开 / 解除关联 / 失联时重新关联）。
        if let Some(doc) = self.quiet_dialog.as_ref().and_then(|q| q.linked.clone()) {
            return Some(self.render_quiet_linked_dialog(doc, cx));
        }
        let q = self.quiet_dialog.as_ref()?;
        let p = self.palette;

        let ids = q.ids.clone();
        let single = ids.len() == 1;
        let batch = !single;
        let title_input = q.title_input.clone();
        let loading = q.loading_libs || q.loading_folders;
        let exporting = q.exporting;
        let creating = q.creating_folder;
        let has_cli = q.cli_bin.is_some();
        let error = q.error.clone();
        let selected_lib = q.selected_lib.clone();
        let selected_folder = q.selected_folder.clone();
        let new_folder_open = q.new_folder_input.is_some();
        let locked = exporting;

        let kinds = self.quiet_selection_kinds();
        let show_highlights = show_highlight_option(&kinds);
        let first_item = ids
            .first()
            .and_then(|id| self.items.iter().find(|item| &item.id == id))
            .cloned();

        // ---- 导出内容：一行卡片，标题 + 来源/时长全部弱化 ----
        let content_meta = if single {
            first_item
                .as_ref()
                .map(|item| source_label(item.source_url.as_deref(), item.kind, item.reading_min))
                .unwrap_or_default()
        } else {
            batch_summary(&kinds)
                .trim_start_matches("已选 ")
                .to_string()
        };
        let mut content_row = h_flex()
            .h(px(42.))
            .px(px(12.))
            .gap(px(12.))
            .items_center()
            .rounded(px(RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider);
        if single {
            // 导出进行中锁定标题框：只读展示已提交的标题，避免中途改动造成误解。
            if exporting {
                let title_now = title_input.read(cx).value().to_string();
                content_row = content_row.child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .child(title_now),
                );
            } else {
                content_row = content_row.child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(Input::new(&title_input).appearance(false)),
                );
            }
        } else {
            content_row = content_row.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text)
                    .child(format!("批量导出 {} 条", ids.len())),
            );
        }
        content_row = content_row.child(
            div()
                .flex_shrink_0()
                .text_size(px(11.5))
                .text_color(p.text_tertiary)
                .child(content_meta),
        );
        let content_section = v_flex()
            .flex_shrink_0()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_tertiary)
                    .child("导出内容"),
            )
            .child(content_row);

        // ---- 正文 ----
        let mut body = v_flex()
            .id("qd:body")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .px(px(24.))
            .pt(px(14.))
            .pb(px(18.))
            .gap(px(14.));

        if let Some(err) = error.filter(|_| has_cli) {
            body = body.child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_start()
                    .p(px(10.))
                    .rounded(px(RADIUS_CARD))
                    .bg(alpha_mul(p.danger, 0.10))
                    .border_1()
                    .border_color(alpha_mul(p.danger, 0.32))
                    .child(icon_el(IconName::CircleAlert, 14., p.danger))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.5))
                            .line_height(relative(1.5))
                            .text_color(p.danger)
                            .child(err),
                    ),
            );
        }

        body = body.child(content_section);
        if let Some(target) = self.render_quiet_target_card(cx) {
            body = body.child(target);
        }
        if let Some(options) = self.render_quiet_options_card(show_highlights, batch, cx) {
            body = body.child(options);
        }

        // ---- 固定底栏 ----
        let can_export = has_cli
            && !selected_lib.is_empty()
            && !selected_folder.is_empty()
            && !loading
            && !locked
            && !creating
            && !new_folder_open;
        let submit_hover = self.hover_value("qd:submit");
        let cancel_hover = self.hover_value("qd:cancel");
        let xml_hover = self.hover_value("qd:xml");
        let close_hover = self.hover_value("qd:close");

        let mut footer_left = h_flex().items_center();
        if show_xml_fallback(ids.len(), &kinds) {
            let fid = ids[0].clone();
            let xml_link = div()
                .id("qd:xml")
                .relative()
                .h(px(30.))
                .px(px(2.))
                .rounded(px(RADIUS_CONTROL))
                .bg(alpha_mul(p.hover, xml_hover))
                .flex()
                .items_center()
                .text_size(px(11.5))
                .text_color(if locked {
                    p.text_tertiary
                } else if xml_hover > 0.01 {
                    p.text_secondary
                } else {
                    p.text_tertiary
                })
                .when(!locked, |d| d.cursor_pointer())
                .child("导出本地 .xml 文件…")
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qd:xml", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this.quiet_dialog.as_ref().is_some_and(|q| q.exporting) {
                        return;
                    }
                    this.close_quiet_export_dialog();
                    this.export_quiet_xml_file(fid.clone(), cx);
                }));
            #[cfg(feature = "devtools")]
            let xml_link = xml_link.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_xml.clone(),
            ));
            footer_left = footer_left.child(xml_link);
        }

        let footer = h_flex()
            .flex_shrink_0()
            .px(px(24.))
            .py(px(12.))
            .border_t_1()
            .border_color(p.divider)
            .justify_between()
            .items_center()
            .gap(px(10.))
            .child(footer_left)
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child({
                        let cancel = text_button(
                            &p,
                            "qd:cancel",
                            TextButtonKind::Secondary,
                            if locked { 0. } else { cancel_hover },
                        )
                        .relative()
                        .when(locked, |d| d.text_color(p.text_tertiary))
                        .when(!locked, |d| d.cursor_pointer())
                        .child("取消")
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("qd:cancel", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if this
                                .quiet_dialog
                                .as_ref()
                                .is_some_and(|q| q.exporting)
                            {
                                return;
                            }
                            this.close_quiet_export_dialog();
                            cx.notify();
                        }));
                        #[cfg(feature = "devtools")]
                        let cancel = cancel.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.quiet_cancel.clone(),
                        ));
                        cancel
                    })
                    .child({
                        let submit = text_button(
                            &p,
                            "qd:submit",
                            TextButtonKind::Primary,
                            if can_export { submit_hover } else { 0. },
                        )
                        .relative()
                        .px(px(16.))
                        .when(can_export, |d| d.cursor_pointer())
                        .when(!can_export, |d| {
                            d.bg(p.hover)
                                .border_color(p.hover)
                                .text_color(p.text_tertiary)
                        })
                        .when(exporting, |d| {
                            d.child(icon_el(IconName::LoaderCircle, 12., p.text_tertiary))
                        })
                        .child(if exporting {
                            "正在导入 Quiet…"
                        } else {
                            "导出到 Quiet"
                        })
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("qd:submit", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.submit_quiet_export(window, cx);
                        }));
                        #[cfg(feature = "devtools")]
                        let submit = submit.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.quiet_submit.clone(),
                        ));
                        submit
                    }),
            );

        // ---- 壳层：圆角 20 + 固定顶栏 + 滚动正文 + 固定底栏 ----
        let shell_w = DIALOG_W.min((self.viewport_w - 32.0).max(320.0));
        let shell_h = (self.viewport_h - 48.0).clamp(DIALOG_MIN_H, DIALOG_H);

        let header = h_flex()
            .flex_shrink_0()
            .px(px(24.))
            .pt(px(16.))
            .pb(px(12.))
            .gap(px(12.))
            .items_start()
            .justify_between()
            .border_b_1()
            .border_color(p.divider)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child("导出到 Quiet"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child("以富文本文档导入到本地 Quiet 知识库"),
                    ),
            )
            .child({
                let close = div()
                    .id("qd:close")
                    .relative()
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, close_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(
                        IconName::X,
                        14.,
                        if locked {
                            p.text_tertiary
                        } else {
                            p.text_secondary
                        },
                    ))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qd:close", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_quiet_export_dialog();
                        cx.notify();
                    }));
                #[cfg(feature = "devtools")]
                let close = close.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.quiet_close.clone(),
                ));
                close
            });

        let mut shell = v_flex()
            .relative()
            .w(px(shell_w))
            .h(px(shell_h))
            .rounded(px(RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            // 捕获阶段：输入框会吞掉 Esc/Enter，这里先于输入框拿到按键。
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let key = ev.keystroke.key.as_str();
                let cmd = ev.keystroke.modifiers.control || ev.keystroke.modifiers.platform;
                if this.handle_quiet_dialog_key(key, cmd, window, cx) {
                    cx.stop_propagation();
                }
            }));
        #[cfg(feature = "devtools")]
        {
            shell = shell.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_dialog.clone(),
            ));
        }
        shell = shell.child(header).child(body).child(footer);

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.close_quiet_export_dialog();
                        cx.notify();
                    }),
                )
                .child(div().absolute().inset_0().bg(hsla(0., 0., 0.04, 0.48)))
                .child(
                    v_flex()
                        .relative()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .child(shell),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    // 父模块 `use gpui_kit::*` 会引入 gpui 的 `test` 宏，测试模块改用显式导入。
    use super::{
        batch_summary, begin_library_switch, can_close, count_kinds, enter_submits, esc_action,
        filtered_folder_indices, pick_default_library, relative_folder, root_matches,
        selection_all_images, show_highlight_option, show_xml_fallback, source_label, EscAction,
        QuietFolder, QuietLibrary,
    };
    use crate::api::ItemKind;

    fn lib(name: &str, available: bool) -> QuietLibrary {
        QuietLibrary {
            name: name.to_string(),
            path: format!("/tmp/{name}"),
            is_default: name == "main",
            available,
        }
    }

    #[test]
    fn default_library_skips_unavailable_and_falls_back_to_first_available() {
        let libs = vec![lib("gone", false), lib("main", false), lib("work", true)];
        // 上次记住的库已不可用：不能盲选它。
        assert_eq!(
            pick_default_library(&libs, Some("gone")).as_deref(),
            Some("work")
        );
        // 没有记住时取首个可用库。
        assert_eq!(pick_default_library(&libs, None).as_deref(), Some("work"));
        // 记住的库可用则优先。
        assert_eq!(
            pick_default_library(&libs, Some("work")).as_deref(),
            Some("work")
        );
        // 全部不可用：不返回任何目标，交给引导报错。
        let dead = vec![lib("gone", false), lib("main", false)];
        assert_eq!(pick_default_library(&dead, Some("main")), None);
        assert_eq!(pick_default_library(&[], Some("main")), None);
    }

    #[test]
    fn batch_summary_reports_articles_and_images() {
        assert_eq!(
            batch_summary(&[ItemKind::Article, ItemKind::Article, ItemKind::Image]),
            "已选 2 篇剪藏 · 1 张图片"
        );
        assert_eq!(batch_summary(&[ItemKind::Image]), "已选 1 张图片");
        assert_eq!(batch_summary(&[ItemKind::Article]), "已选 1 篇剪藏");
        assert_eq!(count_kinds(&[ItemKind::Article]), (1, 0));
        assert_eq!(count_kinds(&[ItemKind::Image, ItemKind::Image]), (0, 2));
    }

    #[test]
    fn image_only_selection_hides_highlights_and_xml_fallback() {
        let images = [ItemKind::Image, ItemKind::Image];
        let articles = [ItemKind::Article];
        let mixed = [ItemKind::Article, ItemKind::Image];

        assert!(selection_all_images(&images));
        assert!(!show_highlight_option(&images));
        assert!(!show_xml_fallback(1, &images));

        assert!(!selection_all_images(&articles));
        assert!(show_highlight_option(&articles));
        assert!(show_xml_fallback(1, &articles));
        assert!(!show_xml_fallback(3, &articles));

        assert!(!selection_all_images(&mixed));
        assert!(!show_xml_fallback(2, &mixed));
        // 空选区不算「纯图」，避免把入口全部藏掉。
        assert!(!selection_all_images(&[]));
    }

    #[test]
    fn exporting_blocks_all_close_paths() {
        assert!(!can_close(true));
        assert!(can_close(false));
        // X / 遮罩 / Esc 共用一个判定。
        assert_eq!(esc_action(true, false, false), EscAction::Ignore);
        assert_eq!(esc_action(true, true, true), EscAction::Ignore);
    }

    #[test]
    fn escape_closes_library_menu_before_dialog() {
        assert_eq!(esc_action(false, true, true), EscAction::CancelNewFolder);
        assert_eq!(esc_action(false, false, true), EscAction::CloseLibMenu);
        assert_eq!(esc_action(false, false, false), EscAction::Close);
    }

    #[test]
    fn source_label_stays_short_and_uses_real_fields() {
        assert_eq!(
            source_label(
                Some("https://example.com/a/b?q=1"),
                ItemKind::Article,
                6
            ),
            "example.com · 文章 · 约 6 分钟"
        );
        // 带用户信息与端口的来源只保留域名。
        assert_eq!(
            source_label(Some("https://alice@example.com:8443/x"), ItemKind::Article, 0),
            "example.com · 文章"
        );
        // 本地相对路径不是域名：只显示类型。
        assert_eq!(
            source_label(Some("files/local/cover.jpg"), ItemKind::Image, 0),
            "图片"
        );
        // 图片没有阅读时长。
        assert_eq!(
            source_label(Some("https://cdn.example.org/pic"), ItemKind::Image, 5),
            "cdn.example.org · 图片"
        );
        assert_eq!(source_label(None, ItemKind::Image, 0), "图片");
    }

    #[test]
    fn library_switch_clears_stale_error_and_folder_tree() {
        let mut error = Some("旧的导出失败".to_string());
        let mut folders = vec![QuietFolder {
            path: "lib/work".into(),
            title: "work".into(),
            depth: 0,
        }];
        let mut loading = false;
        let mut selected_lib = "旧库".to_string();
        let mut selected = "旧库/other".to_string();
        begin_library_switch(
            &mut error,
            &mut folders,
            &mut loading,
            &mut selected_lib,
            &mut selected,
            "lib",
        );
        assert_eq!(error, None);
        assert!(folders.is_empty());
        assert!(loading);
        // selected_lib 必须同步，否则 handle_quiet_folders 会丢弃新库回包、列表永远转圈。
        assert_eq!(selected_lib, "lib");
        assert_eq!(selected, "lib");
    }

    #[test]
    fn enter_submits_only_with_cmd_when_an_input_is_focused() {
        // 搜索框/标题框聚焦：裸 Enter 交给输入框（输入法选词、换行），Cmd/Ctrl+Enter 才提交。
        assert!(!enter_submits(false, true, false, false));
        assert!(enter_submits(true, true, false, false));
        // 无输入框聚焦：裸 Enter 直接导出。
        assert!(enter_submits(false, false, false, false));
        assert!(enter_submits(true, false, false, false));
        // 导出中 / 内联新建目录未收口：任何组合都不提交。
        assert!(!enter_submits(true, false, true, false));
        assert!(!enter_submits(true, false, false, true));
    }

    #[test]
    fn folder_filter_detects_empty_state() {
        let folders = vec![
            QuietFolder {
                path: "lib/work/reading".into(),
                title: "reading".into(),
                depth: 1,
            },
            QuietFolder {
                path: "lib/work/Archive".into(),
                title: "Archive".into(),
                depth: 1,
            },
        ];
        // 空搜索：全量，且库根可见。
        assert_eq!(filtered_folder_indices(&folders, "lib", "  ").len(), 2);
        assert!(root_matches("lib", ""));
        // 大小写不敏感、命中相对路径。
        assert_eq!(
            filtered_folder_indices(&folders, "lib", " READ ").len(),
            1
        );
        // 无匹配：不返回行 → 渲染空态 + 一键清空筛选。
        let none = filtered_folder_indices(&folders, "lib", "zzz");
        assert!(none.is_empty());
        assert!(!root_matches("lib", "zzz"));
        assert_eq!(relative_folder("lib", "lib/work/reading"), "work/reading");
    }
}
