//! 「导出到 Quiet.md（富文本文档）」弹窗：
//! 自动调用本机 `quiet` CLI 列举 Quiet 库与多级文件夹树，支持搜索文件夹、新建子文件夹、
//! 选择是否附带划词高亮与批注、导入后在 Quiet 中打开；若本机未装 CLI 则优雅回退到手动导出 `.xml`。

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::api::ItemId;
use crate::bg::Job;
use crate::palette::{alpha_mul, transparent};
use crate::quiet_cli::{QuietFolder, QuietLibrary};
use crate::ui::widgets::*;
use crate::AppView;

pub(crate) struct QuietExportDialog {
    pub ids: Vec<ItemId>,
    pub title_input: Entity<InputState>,
    pub search_input: Entity<InputState>,
    pub search_text: String,
    pub _subs: Vec<Subscription>,
    pub cli_bin: Option<PathBuf>,
    pub loading_libs: bool,
    pub loading_folders: bool,
    pub exporting: bool,
    pub error: Option<String>,
    pub libraries: Vec<QuietLibrary>,
    pub selected_lib: String,
    pub folders: Vec<QuietFolder>,
    pub selected_folder: String,
    pub include_highlights: bool,
    pub open_after: bool,
    pub new_folder_input: Option<(Entity<InputState>, Subscription)>,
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
        let search_sub = cx.subscribe_in(&search_input, window, |this, ent, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                let v = ent.read(cx).value().to_string();
                if let Some(q) = &mut this.quiet_dialog {
                    q.search_text = v;
                }
                cx.notify();
            }
        });

        self.quiet_dialog = Some(QuietExportDialog {
            ids,
            title_input,
            search_input,
            search_text: String::new(),
            _subs: vec![search_sub],
            cli_bin: None,
            loading_libs: true,
            loading_folders: false,
            exporting: false,
            error: None,
            libraries: Vec::new(),
            selected_lib: self.settings.quiet_library.clone().unwrap_or_default(),
            folders: Vec::new(),
            selected_folder: self.settings.quiet_folder.clone().unwrap_or_default(),
            include_highlights: self.settings.quiet_include_highlights,
            open_after: true,
            new_folder_input: None,
        });
        self.bg.send(Job::QuietLoadLibraries);
        cx.notify();
    }

    pub fn close_quiet_export_dialog(&mut self) {
        self.quiet_dialog = None;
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
                    q.error = Some("Quiet.md 当前没有打开任何库，请先在 Quiet 里添加文件夹。".into());
                    return;
                }
                let chosen = libs
                    .iter()
                    .find(|l| l.name == q.selected_lib)
                    .or_else(|| libs.iter().find(|l| l.is_default))
                    .unwrap_or(&libs[0])
                    .name
                    .clone();
                q.selected_lib = chosen.clone();
                if !q.selected_folder.starts_with(&format!("{chosen}/"))
                    && q.selected_folder != chosen
                {
                    q.selected_folder = chosen.clone();
                }
                q.loading_folders = true;
                self.bg.send(Job::QuietLoadFolders {
                    bin,
                    library: chosen,
                });
            }
            Err(e) => {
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
    ) {
        let Some(q) = &mut self.quiet_dialog else {
            return;
        };
        q.new_folder_input = None;
        match result {
            Ok(created_path) => {
                q.selected_folder = created_path;
                if let Some(bin) = q.cli_bin.clone() {
                    q.loading_folders = true;
                    self.bg.send(Job::QuietLoadFolders { bin, library });
                }
            }
            Err(e) => {
                q.error = Some(e);
            }
        }
    }

    pub fn handle_quiet_cli_done(&mut self, result: std::result::Result<String, String>) {
        match result {
            Ok(msg) => {
                if let Some(q) = &self.quiet_dialog {
                    self.settings.quiet_library = Some(q.selected_lib.clone());
                    self.settings.quiet_folder = Some(q.selected_folder.clone());
                    self.save_preferences();
                }
                self.quiet_dialog = None;
                self.show_notice(msg);
            }
            Err(e) => {
                if let Some(q) = &mut self.quiet_dialog {
                    q.exporting = false;
                    q.error = Some(e);
                }
            }
        }
    }

    fn start_quiet_new_folder_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("新子文件夹名，Enter 创建"));
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let sub = cx.subscribe_in(&input, window, |this, ent, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                let name = ent.read(cx).value().trim().to_string();
                let job = this.quiet_dialog.as_ref().and_then(|q| {
                    let bin = q.cli_bin.clone()?;
                    if name.is_empty() {
                        return None;
                    }
                    Some(Job::QuietCreateFolder {
                        bin,
                        library: q.selected_lib.clone(),
                        parent_in: q.selected_folder.clone(),
                        name,
                    })
                });
                if let Some(j) = job {
                    this.bg.send(j);
                } else if let Some(q) = &mut this.quiet_dialog {
                    q.new_folder_input = None;
                }
                cx.notify();
            }
        });
        if let Some(q) = &mut self.quiet_dialog {
            q.new_folder_input = Some((input, sub));
        }
        cx.notify();
    }

    pub fn render_quiet_export_dialog(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let q = self.quiet_dialog.as_ref()?;
        let p = self.palette;

        let ids = q.ids.clone();
        let single = ids.len() == 1;
        let title_input = q.title_input.clone();
        let search_input = q.search_input.clone();
        let search_kw = q.search_text.trim().to_lowercase();
        let libraries = q.libraries.clone();
        let selected_lib = q.selected_lib.clone();
        let selected_folder = q.selected_folder.clone();
        let folders = q.folders.clone();
        let include_hl = q.include_highlights;
        let open_after = q.open_after;
        let loading = q.loading_libs || q.loading_folders;
        let exporting = q.exporting;
        let has_cli = q.cli_bin.is_some();
        let error = q.error.clone();
        let new_folder_inp = q.new_folder_input.as_ref().map(|(i, _)| i.clone());

        let mut panel = v_flex()
            .w(px(516.0f32.min((self.viewport_w - 32.0).max(320.0))))
            .max_h(px(620.0f32.min((self.viewport_h - 32.0).max(320.0))))
            .p(px(20.))
            .gap(px(14.))
            .rounded(px(crate::palette::RADIUS_DIALOG))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());

        // 标题行
        panel = panel.child(
            h_flex()
                .pb(px(10.))
                .border_b_1()
                .border_color(p.divider)
                .justify_between()
                .items_center()
                .child(
                    h_flex()
                        .gap(px(8.))
                        .items_center()
                        .child(icon_el(IconName::Send, 15., p.accent))
                        .child(
                            div()
                                .text_size(px(14.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child("导出到 Quiet.md（富文本文档）"),
                        ),
                )
                .child(
                    div()
                        .id("qd:close")
                        .w(px(26.))
                        .h(px(26.))
                        .rounded(px(crate::palette::RADIUS_CHIP))
                        .hover(|s| s.bg(p.hover))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .child(icon_el(IconName::X, 14., p.text_secondary))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.close_quiet_export_dialog();
                            cx.notify();
                        })),
                ),
        );

        if let Some(err_msg) = error {
            panel = panel.child(
                div()
                    .p(px(10.))
                    .rounded(px(8.))
                    .bg(alpha_mul(p.danger, 0.10))
                    .text_size(px(12.))
                    .text_color(p.danger)
                    .child(err_msg),
            );
        }

        // 文档标题（单条可编辑）
        if single {
            panel = panel.child(
                v_flex()
                    .gap(px(4.))
                    .child(section_label("文档标题", &p))
                    .child(Input::new(&title_input).small()),
            );
        }

        // 选择 Quiet 库
        if !libraries.is_empty() {
            let mut lib_row = h_flex().gap(px(6.)).flex_wrap();
            for lib in &libraries {
                let lname = lib.name.clone();
                let active = lname == selected_lib;
                lib_row = lib_row.child(
                    div()
                        .id(format!("qd:lib:{lname}"))
                        .h(px(28.))
                        .px(px(10.))
                        .rounded(px(8.))
                        .bg(if active { p.accent_soft } else { p.subtle })
                        .border_1()
                        .border_color(if active { p.accent } else { transparent() })
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(px(12.5))
                        .font_weight(if active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if active { p.accent } else { p.text_secondary })
                        .child(lname.clone())
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let job = this.quiet_dialog.as_mut().and_then(|qd| {
                                qd.selected_lib = lname.clone();
                                qd.selected_folder = lname.clone();
                                qd.folders.clear();
                                qd.loading_folders = true;
                                qd.cli_bin.clone().map(|bin| Job::QuietLoadFolders {
                                    bin,
                                    library: lname.clone(),
                                })
                            });
                            if let Some(j) = job {
                                this.bg.send(j);
                            }
                            cx.notify();
                        })),
                );
            }
            panel = panel.child(
                v_flex()
                    .gap(px(5.))
                    .child(section_label("选择 Quiet 库", &p))
                    .child(lib_row),
            );
        }

        // 选择具体文件夹 + 搜索 + 新建子文件夹
        if has_cli && !selected_lib.is_empty() {
            let mut fld_sec = v_flex().gap(px(8.)).child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(6.))
                            .items_center()
                            .child(section_label("目标位置", &p))
                            .child(
                                div()
                                    .px(px(8.))
                                    .h(px(22.))
                                    .rounded(px(crate::palette::RADIUS_CHIP))
                                    .bg(p.accent_soft)
                                    .flex()
                                    .items_center()
                                    .min_w(px(0.))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.accent)
                                    .text_ellipsis()
                                    .child(selected_folder.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id("qd:new-folder")
                            .px(px(9.))
                            .h(px(24.))
                            .rounded(px(crate::palette::RADIUS_CHIP))
                            .bg(p.subtle)
                            .border_1()
                            .border_color(p.border)
                            .hover(|s| s.bg(p.hover))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .flex_shrink_0()
                            .cursor_pointer()
                            .text_size(px(11.5))
                            .text_color(p.text_secondary)
                            .child(icon_el(IconName::FolderPlus, 12., p.text_secondary))
                            .child("新建子文件夹")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.start_quiet_new_folder_input(window, cx);
                            })),
                    ),
            );

            fld_sec = fld_sec.child(
                h_flex()
                    .h(px(32.))
                    .px(px(9.))
                    .gap(px(6.))
                    .rounded(px(8.))
                    .bg(p.canvas)
                    .border_1()
                    .border_color(p.border)
                    .items_center()
                    .child(icon_el(IconName::Search, 13., p.text_tertiary))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(Input::new(&search_input).appearance(false)),
                    ),
            );
            if let Some(nf_inp) = new_folder_inp {
                fld_sec = fld_sec.child(Input::new(&nf_inp).small());
            }

            let mut list = v_flex()
                .id("qd:folder-list")
                .size_full()
                .p(px(5.))
                .gap(px(2.))
                .overflow_y_scrollbar();

            if loading {
                list = list.child(
                    div()
                        .p(px(12.))
                        .text_size(px(12.))
                        .text_color(p.text_tertiary)
                        .child("正在读取 Quiet 文件夹…"),
                );
            } else {
                // 库根目录项
                let root_sel = selected_folder == selected_lib;
                let root_name = selected_lib.clone();
                if search_kw.is_empty() || root_name.to_lowercase().contains(&search_kw) {
                    list = list.child(
                        h_flex()
                            .id("qd:fld:root")
                            .h(px(28.))
                            .flex_shrink_0()
                            .px(px(8.))
                            .gap(px(6.))
                            .rounded(px(crate::palette::RADIUS_CHIP))
                            .bg(if root_sel {
                                p.accent_soft
                            } else {
                                transparent()
                            })
                            .hover(|s| s.bg(if root_sel { p.accent_soft } else { p.hover }))
                            .items_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::Folders, 13., p.accent))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(12.5))
                                    .font_weight(if root_sel {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if root_sel { p.accent } else { p.text })
                                    .child(format!("{root_name}（库根目录）")),
                            )
                            .when(root_sel, |d| d.child(icon_el(IconName::Check, 13., p.accent)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(qd) = &mut this.quiet_dialog {
                                    qd.selected_folder = root_name.clone();
                                }
                                cx.notify();
                            })),
                    );
                }

                for f in &folders {
                    if !search_kw.is_empty() && !f.path.to_lowercase().contains(&search_kw) {
                        continue;
                    }
                    let fpath = f.path.clone();
                    let active = selected_folder == fpath;
                    let indent = if search_kw.is_empty() {
                        8.0 + (f.depth.min(5) as f32) * 14.0
                    } else {
                        8.0
                    };
                    let display = if search_kw.is_empty() {
                        f.title.clone()
                    } else {
                        f.path
                            .strip_prefix(&format!("{selected_lib}/"))
                            .unwrap_or(&f.path)
                            .to_string()
                    };
                    list = list.child(
                        h_flex()
                            .id(format!("qd:fld:{fpath}"))
                            .h(px(28.))
                            .flex_shrink_0()
                            .pl(px(indent))
                            .pr(px(8.))
                            .gap(px(6.))
                            .rounded(px(crate::palette::RADIUS_CHIP))
                            .bg(if active { p.accent_soft } else { transparent() })
                            .hover(|s| s.bg(if active { p.accent_soft } else { p.hover }))
                            .items_center()
                            .cursor_pointer()
                            .child(icon_el(
                                IconName::Folder,
                                13.,
                                if active { p.accent } else { p.text_secondary },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(12.5))
                                    .font_weight(if active {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if active { p.accent } else { p.text })
                                    .text_ellipsis()
                                    .child(display),
                            )
                            .when(active, |d| d.child(icon_el(IconName::Check, 13., p.accent)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(qd) = &mut this.quiet_dialog {
                                    qd.selected_folder = fpath.clone();
                                }
                                cx.notify();
                            })),
                    );
                }
            }

            let list_frame = div()
                .h(px(216.))
                .w_full()
                .rounded(px(crate::palette::RADIUS_CARD))
                .bg(p.subtle)
                .border_1()
                .border_color(p.border)
                .overflow_hidden()
                .child(list);

            fld_sec = fld_sec.child(list_frame);
            panel = panel.child(fld_sec);
        }

        // 选项复选框
        panel = panel.child(
            h_flex()
                .gap(px(16.))
                .items_center()
                .child(
                    h_flex()
                        .id("qd:opt-hl")
                        .gap(px(6.))
                        .items_center()
                        .cursor_pointer()
                        .child(icon_el(
                            if include_hl {
                                IconName::CircleCheck
                            } else {
                                IconName::CircleDot
                            },
                            14.,
                            if include_hl {
                                p.accent
                            } else {
                                p.text_tertiary
                            },
                        ))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.text_secondary)
                                .child("附带划词高亮与批注"),
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if let Some(qd) = &mut this.quiet_dialog {
                                qd.include_highlights = !qd.include_highlights;
                            }
                            cx.notify();
                        })),
                )
                .child(
                    h_flex()
                        .id("qd:opt-open")
                        .gap(px(6.))
                        .items_center()
                        .cursor_pointer()
                        .child(icon_el(
                            if open_after {
                                IconName::CircleCheck
                            } else {
                                IconName::CircleDot
                            },
                            14.,
                            if open_after {
                                p.accent
                            } else {
                                p.text_tertiary
                            },
                        ))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.text_secondary)
                                .child("导出后在 Quiet 中打开"),
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if let Some(qd) = &mut this.quiet_dialog {
                                qd.open_after = !qd.open_after;
                            }
                            cx.notify();
                        })),
                ),
        );

        // 底部按钮行
        let can_cli_export = has_cli && !selected_folder.is_empty() && !exporting && !loading;
        let ids_fallback = ids.clone();
        let mut footer = h_flex()
            .pt(px(12.))
            .border_t_1()
            .border_color(p.divider)
            .justify_between()
            .items_center();
        if ids_fallback.len() == 1 {
            let fid = ids_fallback[0].clone();
            footer = footer.child(
                div()
                    .id("qd:xml-fallback")
                    .h(px(32.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(p.divider)
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(p.text_secondary)
                    .child("导出本地 .xml 文件…")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.close_quiet_export_dialog();
                        this.export_quiet_xml_file(fid.clone(), cx);
                    })),
            );
        } else {
            footer = footer.child(div());
        }

        footer = footer.child(
            h_flex()
                .gap(px(8.))
                .child(
                    div()
                        .id("qd:cancel")
                        .h(px(32.))
                        .px(px(14.))
                        .rounded(px(8.))
                        .bg(p.subtle)
                        .hover(|s| s.bg(p.hover))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(px(12.5))
                        .text_color(p.text_secondary)
                        .child("取消")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.close_quiet_export_dialog();
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("qd:submit")
                        .h(px(32.))
                        .px(px(16.))
                        .rounded(px(8.))
                        .bg(if can_cli_export {
                            p.accent
                        } else {
                            alpha_mul(p.accent, 0.35)
                        })
                        .flex()
                        .items_center()
                        .when(can_cli_export, |d| d.cursor_pointer())
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(white())
                        .child(if exporting {
                            "正在导入 Quiet…"
                        } else {
                            "导出为富文本文档"
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if !can_cli_export {
                                return;
                            }
                            let title_val = this
                                .quiet_dialog
                                .as_ref()
                                .map(|qd| qd.title_input.read(cx).value().to_string());
                            let job = this.quiet_dialog.as_mut().and_then(|qd| {
                                let bin = qd.cli_bin.clone()?;
                                qd.exporting = true;
                                qd.error = None;
                                Some(Job::QuietCliImport {
                                    bin,
                                    ids: qd.ids.clone(),
                                    target_in: qd.selected_folder.clone(),
                                    title_override: if qd.ids.len() == 1 {
                                        title_val
                                    } else {
                                        None
                                    },
                                    include_highlights: qd.include_highlights,
                                    open_after: qd.open_after,
                                })
                            });
                            if let Some(j) = job {
                                this.bg.send(j);
                            }
                            cx.notify();
                        })),
                ),
        );

        panel = panel.child(footer);

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(hsla(0., 0., 0., 0.42))
                .flex()
                .items_center()
                .justify_center()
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
                .child(panel),
        )
    }
}
