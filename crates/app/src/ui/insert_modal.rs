//! 「插入到正文」弹窗：往已保存文章的正文里插入一段文字、一张图库图片 / 一个图库视频，
//! 或剪贴板里的图片。插入在后台线程执行，成功后关闭弹窗并重载正文、重新同步高亮；
//! 失败时在弹窗里显示错误，正文不变。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::api::{
    ArticleInsert, InsertContent, InsertPosition, Item, ItemId, ItemKind, ItemSummary, Page,
};
use crate::bg::{BodyEditOp, Job};
use crate::palette::{alpha_mul, transparent};
use crate::ui::reader_pane::{
    inserted_block_reveal_range, removal_reveal_range, BODY_EDIT_PENDING_NOTICE,
};
use crate::ui::widgets::*;
use crate::AppView;

/// 素材库每页条数。
const GALLERY_PAGE_SIZE: usize = 60;

/// 素材库分页请求的代号；全局递增，弹窗关了再开也不会误收上一次的结果。
static GALLERY_GENERATION: AtomicU64 = AtomicU64::new(1);

fn next_gallery_generation() -> u64 {
    GALLERY_GENERATION.fetch_add(1, Ordering::Relaxed)
}

/// 插入位置：选中段落之前还是之后。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InsertSide {
    Before,
    After,
}

/// 插入内容来源。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InsertTab {
    Text,
    Gallery,
    Clipboard,
}

pub(crate) struct InsertDialog {
    pub article_id: ItemId,
    /// 选区的 content.md 字节范围 (start, end)；`None` 表示从底栏「插入到文末」打开，不显示位置选项。
    pub selection: Option<(usize, usize)>,
    pub side: InsertSide,
    pub tab: InsertTab,
    pub text_input: Entity<TextareaState>,
    pub search_input: Entity<InputState>,
    pub gallery: Vec<ItemSummary>,
    pub gallery_total: usize,
    /// 最近一次分页请求的代号；0 表示还没请求过素材库。
    pub gallery_gen: u64,
    pub gallery_loading: bool,
    pub selected_gallery: Option<ItemId>,
    /// 最近一次读到的剪贴板图片；切到「剪贴板图片」时同步读取，`None` 即剪贴板里没有图片。
    pub clipboard_image: Option<Arc<Image>>,
    pub busy: bool,
    pub error: Option<String>,
    pub _subs: Vec<Subscription>,
}

/// 选区 + 前后选项 → 核心库的插入位置；没有选区时追加到文末。
pub(crate) fn insert_position(selection: Option<(usize, usize)>, side: InsertSide) -> InsertPosition {
    let Some((start, end)) = selection else {
        return InsertPosition::End;
    };
    match side {
        InsertSide::Before => InsertPosition::Before(start),
        InsertSide::After => InsertPosition::After(end),
    }
}

/// 插入 / 删除成功后要定位的新正文源码范围。
///
/// 插入：新增的那条记录（不在旧记录里的；找不到时取最后一条）对应的块。
/// 删除：被删记录（在旧记录里、不在新记录里的）原位置之后的第一个块，删的是文末则取最后一块。
pub(crate) fn body_edit_reveal_range(
    op: BodyEditOp,
    old_inserts: &[ArticleInsert],
    new_inserts: &[ArticleInsert],
    markdown: &str,
) -> Option<std::ops::Range<usize>> {
    let in_old = |record: &ArticleInsert| old_inserts.iter().any(|o| o.id == record.id);
    let in_new = |record: &ArticleInsert| new_inserts.iter().any(|n| n.id == record.id);
    match op {
        BodyEditOp::Insert => {
            let added = new_inserts
                .iter()
                .find(|record| !in_old(record))
                .or(new_inserts.last())?;
            inserted_block_reveal_range(markdown, added.offset, &added.markdown)
        }
        BodyEditOp::Remove => {
            let removed = old_inserts.iter().find(|record| !in_new(record))?;
            removal_reveal_range(markdown, removed.offset)
        }
    }
}

/// 剪贴板里的第一张图片（文字、文件路径等条目忽略）。
pub(crate) fn first_clipboard_image(item: &ClipboardItem) -> Option<Image> {
    item.entries().iter().find_map(|entry| match entry {
        ClipboardEntry::Image(img) => Some(img.clone()),
        _ => None,
    })
}

/// 插入记录在侧栏里的一行摘要：图片 / 视频显示文件名，文字取首行并截断。
pub(crate) fn insert_summary_line(markdown: &str, file: Option<&str>) -> String {
    if let Some(name) = file.and_then(|f| f.rsplit('/').next()) {
        return name.to_string();
    }
    let first_line = markdown
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let mut out: String = first_line.chars().take(60).collect();
    if first_line.chars().count() > 60 {
        out.push('…');
    }
    out
}

impl AppView {
    /// 打开插入弹窗。`selection` 为选区（或右键命中块）的字节范围，`None` 表示插到文末；
    /// `side` 为「段落前 / 段落后」的预置值，弹窗里仍可改。
    pub fn open_insert_dialog(
        &mut self,
        selection: Option<(usize, usize)>,
        side: InsertSide,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(article_id) = self.clip_reader.as_ref().map(|c| c.id.clone()) else {
            return;
        };
        if self.reject_while_body_edit_pending() {
            return;
        }
        if let Some(clip) = &mut self.clip_reader {
            clip.pending_sel = None;
            clip.sel_popover_pos = None;
            if let Some(tv) = clip.tv_state.clone() {
                tv.update(cx, |s, cx| s.clear_selection(cx));
            }
        }

        let text_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("输入要插入的文字（支持 Markdown），⌘V 粘贴")
                .auto_grow(4, 10)
        });
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("搜索图库素材…"));
        let text_sub = cx.subscribe_in(&text_input, window, |_, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        let search_sub =
            cx.subscribe_in(&search_input, window, |this, _, ev: &InputEvent, _, cx| {
                if !matches!(ev, InputEvent::Change) {
                    return;
                }
                this.request_insert_gallery_page(false, cx);
                cx.notify();
            });
        text_input.read(cx).focus_handle(cx).focus(window, cx);

        self.insert_dialog = Some(InsertDialog {
            article_id,
            selection,
            side,
            tab: InsertTab::Text,
            text_input,
            search_input,
            gallery: Vec::new(),
            gallery_total: 0,
            gallery_gen: 0,
            gallery_loading: false,
            selected_gallery: None,
            clipboard_image: None,
            busy: false,
            error: None,
            _subs: vec![text_sub, search_sub],
        });
        cx.notify();
    }

    /// 无条件关闭弹窗（插入成功后、切换库时用）。
    pub fn close_insert_dialog(&mut self) {
        self.insert_dialog = None;
    }

    /// 用户主动关闭（Esc、遮罩、X、取消）。插入进行中不允许关，避免结果回来前又去改高亮。
    pub fn dismiss_insert_dialog(&mut self) {
        let busy = self.insert_dialog.as_ref().is_some_and(|d| d.busy);
        if busy {
            return;
        }
        self.close_insert_dialog();
    }

    /// 按搜索框当前关键词请求素材库的一页。`more` 为 true 时接着已加载的往后翻，否则从头查。
    fn request_insert_gallery_page(&mut self, more: bool, cx: &App) {
        let Some(d) = &mut self.insert_dialog else {
            return;
        };
        let offset = if more { d.gallery.len() } else { 0 };
        if !more {
            d.gallery.clear();
            d.gallery_total = 0;
        }
        d.gallery_gen = next_gallery_generation();
        d.gallery_loading = true;
        let job = Job::InsertGalleryPage {
            generation: d.gallery_gen,
            text: d.search_input.read(cx).value().to_string(),
            offset,
            limit: GALLERY_PAGE_SIZE,
        };
        self.bg.send(job);
    }

    fn switch_insert_tab(&mut self, tab: InsertTab, cx: &mut Context<Self>) {
        let Some(d) = &mut self.insert_dialog else {
            return;
        };
        d.tab = tab;
        d.error = None;
        let gallery_never_requested = d.gallery_gen == 0;
        if tab == InsertTab::Gallery && gallery_never_requested {
            self.request_insert_gallery_page(false, cx);
        }
        if tab == InsertTab::Clipboard {
            self.read_insert_clipboard(cx);
        }
        cx.notify();
    }

    fn read_insert_clipboard(&mut self, cx: &mut Context<Self>) {
        let image = cx
            .read_from_clipboard()
            .and_then(|item| first_clipboard_image(&item))
            .map(Arc::new);
        if let Some(d) = &mut self.insert_dialog {
            d.clipboard_image = image;
        }
    }

    fn submit_insert(&mut self, cx: &mut Context<Self>) {
        let body_edit_pending = self.clip_body_edit_pending();
        let Some(d) = &mut self.insert_dialog else {
            return;
        };
        if d.busy {
            return;
        }
        if body_edit_pending {
            d.error = Some(BODY_EDIT_PENDING_NOTICE.into());
            return;
        }
        let content = match d.tab {
            InsertTab::Text => {
                let text = d.text_input.read(cx).value().to_string();
                if text.trim().is_empty() {
                    d.error = Some("请输入要插入的文字".into());
                    return;
                }
                InsertContent::Text(text)
            }
            InsertTab::Gallery => match &d.selected_gallery {
                Some(id) => InsertContent::GalleryItem(id.clone()),
                None => {
                    d.error = Some("先选择一张图片或一个视频".into());
                    return;
                }
            },
            InsertTab::Clipboard => match &d.clipboard_image {
                Some(img) => InsertContent::ImageBytes(img.bytes().to_vec()),
                None => {
                    d.error = Some("剪贴板里没有图片".into());
                    return;
                }
            },
        };
        d.busy = true;
        d.error = None;
        let job = Job::InsertIntoArticle {
            id: d.article_id.clone(),
            position: insert_position(d.selection, d.side),
            content,
        };
        let article_id = d.article_id.clone();
        self.mark_body_edit_pending(&article_id);
        self.bg.send(job);
    }

    /// 侧栏「删除」：从正文移除插入块并删掉记录。正文编辑进行中时拒绝，也挡住重复点击。
    pub fn remove_article_insert(&mut self, article_id: ItemId, insert_id: String) {
        if self.reject_while_body_edit_pending() {
            return;
        }
        self.mark_body_edit_pending(&article_id);
        self.bg.send(Job::RemoveArticleInsert {
            id: article_id,
            insert_id,
        });
    }

    /// 正文编辑发往后台：锁住当前文章的高亮与正文改动，直到 `ArticleBodyEdited` 回来。
    fn mark_body_edit_pending(&mut self, article_id: &ItemId) {
        let Some(clip) = &mut self.clip_reader else {
            return;
        };
        if &clip.id != article_id {
            return;
        }
        clip.body_edit_pending = true;
        clip.pending_sel = None;
        clip.sel_popover_pos = None;
    }

    pub fn handle_insert_gallery_page(
        &mut self,
        generation: u64,
        offset: usize,
        page: std::result::Result<Page, String>,
    ) {
        let Some(d) = &mut self.insert_dialog else {
            return;
        };
        if d.gallery_gen != generation {
            return;
        }
        d.gallery_loading = false;
        match page {
            Ok(page) => {
                let is_next_page = offset == d.gallery.len();
                if is_next_page {
                    d.gallery.extend(page.items);
                }
                d.gallery_total = page.total;
            }
            Err(e) => d.error = Some(e),
        }
    }

    /// 后台插入 / 删除插入完成：成功则用新条目与新正文重建阅读视图，失败则提示。
    pub fn handle_article_body_edited(
        &mut self,
        id: ItemId,
        op: BodyEditOp,
        result: std::result::Result<(Item, String), String>,
        cx: &mut Context<Self>,
    ) {
        // 成功或失败都先解锁，避免界面卡在「正文正在更新」。
        if let Some(clip) = self.clip_reader.as_mut().filter(|c| c.id == id) {
            clip.body_edit_pending = false;
        }
        let dialog_for_article = self
            .insert_dialog
            .as_ref()
            .is_some_and(|d| d.article_id == id);
        let (item, markdown) = match result {
            Ok(ok) => ok,
            Err(e) => {
                match (op, &mut self.insert_dialog) {
                    (BodyEditOp::Insert, Some(d)) if dialog_for_article => {
                        d.busy = false;
                        d.error = Some(e);
                    }
                    (BodyEditOp::Insert, _) => self.show_notice(format!("插入失败：{e}")),
                    (BodyEditOp::Remove, _) => {
                        self.show_notice(format!("删除插入内容失败：{e}"))
                    }
                }
                return;
            }
        };

        if let Some(slot) = std::rc::Rc::make_mut(&mut self.items)
            .iter_mut()
            .find(|i| i.id == id)
        {
            slot.highlight_count = item.highlights.len();
        }
        if matches!(&self.sel_item, Some((cur, _, _)) if cur == &id) {
            let exif = self.sel_item.as_ref().and_then(|(_, _, e)| e.clone());
            self.sel_item = Some((id.clone(), item.clone(), exif));
        }
        let mut reveal_target = None;
        if let Some(clip) = self.clip_reader.as_mut().filter(|c| c.id == id) {
            let old_inserts = clip
                .item
                .as_ref()
                .map(|old| old.inserts.as_slice())
                .unwrap_or_default();
            reveal_target = body_edit_reveal_range(op, old_inserts, &item.inserts, &markdown);
            clip.item = Some(item);
            clip.markdown = Some(markdown);
            clip.error = None;
            self.rebuild_clip_text_view(cx);
        }
        // 正文视图重建后滚到插入块 / 删除处，不回开头。
        if let Some(range) = reveal_target {
            self.reveal_body_source(range, cx);
        }

        match op {
            BodyEditOp::Insert => {
                if dialog_for_article {
                    // 成功路径无视 busy 直接关闭。
                    self.close_insert_dialog();
                }
                self.show_notice("已插入到正文".into());
            }
            BodyEditOp::Remove => self.show_notice("已删除插入内容".into()),
        }
    }

    pub fn render_insert_dialog(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let d = self.insert_dialog.as_ref()?;
        let p = self.palette;

        let show_position = d.selection.is_some();
        let side = d.side;
        let tab = d.tab;
        let busy = d.busy;
        let error = d.error.clone();
        let text_input = d.text_input.clone();
        let search_input = d.search_input.clone();
        // 渲染素材网格要 `&mut self` 取缩略图，只能先拷出来；其它分页用不到就不拷。
        let gallery = if tab == InsertTab::Gallery {
            d.gallery.clone()
        } else {
            Vec::new()
        };
        let gallery_total = d.gallery_total;
        let gallery_loading = d.gallery_loading;
        let selected_gallery = d.selected_gallery.clone();
        let clipboard_image = d.clipboard_image.clone();
        let text_empty = text_input.read(cx).value().trim().is_empty();

        let has_content = match tab {
            InsertTab::Text => !text_empty,
            InsertTab::Gallery => selected_gallery.is_some(),
            InsertTab::Clipboard => clipboard_image.is_some(),
        };
        let can_submit = has_content && !busy;

        let mut panel = v_flex()
            .w(px(560.))
            .max_h(px(660.))
            .p(px(20.))
            .gap(px(14.))
            .rounded(px(14.))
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
                        .child(icon_el(IconName::Plus, 15., p.accent))
                        .child(
                            div()
                                .text_size(px(14.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child(if show_position {
                                    "插入到正文"
                                } else {
                                    "插入到文末"
                                }),
                        ),
                )
                .child(
                    div()
                        .id("ins:close")
                        .w(px(26.))
                        .h(px(26.))
                        .rounded(px(6.))
                        .hover(|s| s.bg(p.hover))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .child(icon_el(IconName::X, 14., p.text_secondary))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.dismiss_insert_dialog();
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

        // 位置：段落前 / 段落后
        if show_position {
            let mut row = h_flex().gap(px(6.));
            for (key, label, value) in [
                ("before", "段落前", InsertSide::Before),
                ("after", "段落后", InsertSide::After),
            ] {
                let active = side == value;
                row = row.child(
                    choice_chip(format!("ins:side:{key}"), label, active, &p).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(d) = &mut this.insert_dialog {
                                d.side = value;
                            }
                            cx.notify();
                        }),
                    ),
                );
            }
            panel = panel.child(
                v_flex()
                    .gap(px(5.))
                    .child(section_label("插入位置", &p))
                    .child(row),
            );
        }

        // 内容来源切换
        let mut tabs = h_flex().gap(px(6.));
        for (key, label, value) in [
            ("text", "文字", InsertTab::Text),
            ("gallery", "素材库", InsertTab::Gallery),
            ("clipboard", "剪贴板图片", InsertTab::Clipboard),
        ] {
            let active = tab == value;
            tabs = tabs.child(
                choice_chip(format!("ins:tab:{key}"), label, active, &p).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.switch_insert_tab(value, cx);
                    },
                )),
            );
        }
        panel = panel.child(
            v_flex()
                .gap(px(5.))
                .child(section_label("插入内容", &p))
                .child(tabs),
        );

        // 内容区
        let body = match tab {
            InsertTab::Text => v_flex().gap(px(4.)).child(
                div()
                    .p(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(p.border)
                    .bg(p.canvas)
                    .text_size(px(13.))
                    .child(Textarea::new(&text_input)),
            ),
            InsertTab::Gallery => self.render_insert_gallery(
                &gallery,
                gallery_total,
                gallery_loading,
                selected_gallery.as_deref(),
                &search_input,
                cx,
            ),
            InsertTab::Clipboard => render_insert_clipboard(clipboard_image, &p, cx),
        };
        panel = panel.child(body);

        // 底部按钮
        panel = panel.child(
            h_flex()
                .pt(px(4.))
                .gap(px(8.))
                .justify_end()
                .items_center()
                .child(
                    div()
                        .id("ins:cancel")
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
                            this.dismiss_insert_dialog();
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("ins:submit")
                        .h(px(32.))
                        .px(px(16.))
                        .rounded(px(8.))
                        .bg(if can_submit {
                            p.accent
                        } else {
                            alpha_mul(p.accent, 0.35)
                        })
                        .flex()
                        .items_center()
                        .when(can_submit, |d| d.cursor_pointer())
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(white())
                        .child(if busy { "正在插入…" } else { "插入" })
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.submit_insert(cx);
                            cx.notify();
                        })),
                ),
        );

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
                        this.dismiss_insert_dialog();
                        cx.notify();
                    }),
                )
                .child(panel),
        )
    }

    fn render_insert_gallery(
        &mut self,
        gallery: &[ItemSummary],
        total: usize,
        loading: bool,
        selected: Option<&str>,
        search_input: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let mut grid = h_flex().flex_wrap().gap(px(8.));
        for summary in gallery {
            let thumb = self.thumb_for(&summary.id, 256);
            let is_selected = selected == Some(summary.id.as_str());
            let is_video = summary.kind == ItemKind::Video;
            let pick_id = summary.id.clone();
            let tile = div()
                .id(format!("ins:g:{}", summary.id))
                .relative()
                .w(px(96.))
                .h(px(96.))
                .rounded(px(8.))
                .overflow_hidden()
                .bg(p.subtle)
                .border_2()
                .border_color(if is_selected { p.accent } else { transparent() })
                .cursor_pointer()
                .children(
                    thumb.map(|path| img(path.as_path()).size_full().object_fit(ObjectFit::Cover)),
                )
                .when(is_video, |d| {
                    d.child(
                        div()
                            .absolute()
                            .right(px(4.))
                            .bottom(px(4.))
                            .w(px(20.))
                            .h(px(20.))
                            .rounded(px(10.))
                            .bg(hsla(0., 0., 0., 0.55))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_el(IconName::Play, 11., white())),
                    )
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(d) = &mut this.insert_dialog {
                        d.selected_gallery = Some(pick_id.clone());
                        d.error = None;
                    }
                    cx.notify();
                }));
            grid = grid.child(tile);
        }

        let mut list = v_flex()
            .id("ins:gallery")
            .h(px(316.))
            .gap(px(8.))
            .overflow_y_scrollbar()
            .child(grid);

        let is_empty = gallery.is_empty();
        if is_empty && !loading {
            list = list.child(
                div()
                    .pt(px(20.))
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child("图库里没有匹配的图片或视频"),
            );
        }
        let has_more = gallery.len() < total;
        if loading {
            list = list.child(
                div()
                    .py(px(6.))
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child("正在加载…"),
            );
        } else if has_more {
            list = list.child(
                div()
                    .id("ins:gallery-more")
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .bg(p.subtle)
                    .hover(|s| s.bg(p.hover))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(p.text_secondary)
                    .child(format!("加载更多（{}/{}）", gallery.len(), total))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.request_insert_gallery_page(true, cx);
                        cx.notify();
                    })),
            );
        }

        v_flex()
            .gap(px(8.))
            .child(Input::new(search_input).small())
            .child(list)
    }
}

fn render_insert_clipboard(
    image: Option<Arc<Image>>,
    p: &crate::palette::Palette,
    cx: &mut Context<AppView>,
) -> Div {
    let preview = match image {
        Some(image) => div()
            .h(px(260.))
            .rounded(px(8.))
            .overflow_hidden()
            .bg(p.subtle)
            .child(img(image).size_full().object_fit(ObjectFit::Contain)),
        None => div()
            .h(px(120.))
            .rounded(px(8.))
            .bg(p.subtle)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(12.5))
            .text_color(p.text_tertiary)
            .child("剪贴板里没有图片"),
    };
    v_flex().gap(px(8.)).child(preview).child(
        h_flex().justify_end().child(
            div()
                .id("ins:clip-reload")
                .h(px(26.))
                .px(px(10.))
                .rounded(px(6.))
                .bg(p.subtle)
                .hover(|s| s.bg(p.hover))
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(p.text_secondary)
                .child("重新读取剪贴板")
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.read_insert_clipboard(cx);
                    cx.notify();
                })),
        ),
    )
}

/// 单选胶囊（位置 / 内容来源），样式同 Quiet 弹窗的库选择。
fn choice_chip(
    id: String,
    label: &'static str,
    active: bool,
    p: &crate::palette::Palette,
) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .h(px(28.))
        .px(px(12.))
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
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn position_follows_selection_and_side() {
        assert_eq!(insert_position(None, InsertSide::Before), InsertPosition::End);
        assert_eq!(insert_position(None, InsertSide::After), InsertPosition::End);
        assert_eq!(
            insert_position(Some((3, 9)), InsertSide::Before),
            InsertPosition::Before(3)
        );
        assert_eq!(
            insert_position(Some((3, 9)), InsertSide::After),
            InsertPosition::After(9)
        );
    }

    #[::core::prelude::v1::test]
    fn clipboard_text_is_not_an_image() {
        let text_only = ClipboardItem::new_string("hello".into());
        assert!(first_clipboard_image(&text_only).is_none());

        let png = Image::from_bytes(ImageFormat::Png, vec![1, 2, 3]);
        let mixed = ClipboardItem {
            entries: vec![
                ClipboardEntry::String(ClipboardString::new("caption".into())),
                ClipboardEntry::Image(png.clone()),
            ],
        };
        assert_eq!(first_clipboard_image(&mixed), Some(png));
    }

    #[::core::prelude::v1::test]
    fn summary_prefers_file_name_then_first_text_line() {
        assert_eq!(
            insert_summary_line("![](files/inline/ab12cd34.png)", Some("files/inline/ab12cd34.png")),
            "ab12cd34.png"
        );
        assert_eq!(insert_summary_line("\n\n  第一行\n第二行", None), "第一行");
        let long = "字".repeat(80);
        let line = insert_summary_line(&long, None);
        assert_eq!(line.chars().count(), 61);
        assert!(line.ends_with('…'));
    }

    use crate::api::{
        Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold,
    };
    use crate::ui::reader_pane::{block_slices, top_level_block_ranges};

    const BLOCK_MD: &str =
        "# 标题\n\n第一段文字。\n\n![](files/inline/a.png)\n\n[▶ 视频](files/video/x.mp4)\n\n结尾段落。\n";

    fn open_article(markdown: &str) -> (tempfile::TempDir, Fullfold, ItemId) {
        let tmp = tempfile::tempdir().unwrap();
        let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
        let payload = CapturePayload {
            kind: CaptureKind::Article,
            source: CaptureSource {
                url: "https://example.com/right-click".to_string(),
                title: "右键插入".to_string(),
                ..Default::default()
            },
            article: Some(CaptureArticle {
                markdown: markdown.to_string(),
                html: "<p>x</p>".to_string(),
                text: String::new(),
                reading_min: 1,
            }),
            ..Default::default()
        };
        let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
        assert_eq!(report.accepted, 1, "{report:?}");
        let id = report.items[0].clone();
        // 覆盖成测试正文，保证块结构完全可控。
        std::fs::write(backend.article(&id).unwrap().markdown_path, markdown).unwrap();
        (tmp, backend, id)
    }

    fn read_md(backend: &Fullfold, id: &ItemId) -> String {
        std::fs::read_to_string(backend.article(id).unwrap().markdown_path).unwrap()
    }

    /// 右键第 `block_ix` 个顶层块后按 `side` 插入一段文字，返回新正文与插入记录。
    fn insert_at_block(block_ix: usize, side: InsertSide) -> (String, Item) {
        let (_tmp, backend, id) = open_article(BLOCK_MD);
        let blocks = top_level_block_ranges(BLOCK_MD).unwrap();
        let block = &blocks[block_ix];
        let position = insert_position(Some((block.start, block.end)), side);
        let item = backend
            .insert_into_article(&id, position, InsertContent::Text("新插入".into()))
            .unwrap();
        (read_md(&backend, &id), item)
    }

    #[::core::prelude::v1::test]
    fn right_click_preset_maps_to_block_bounds() {
        let blocks = top_level_block_ranges(BLOCK_MD).unwrap();
        let image = &blocks[2];
        assert_eq!(&BLOCK_MD[image.clone()], "![](files/inline/a.png)");
        assert_eq!(
            insert_position(Some((image.start, image.end)), InsertSide::Before),
            InsertPosition::Before(image.start)
        );
        assert_eq!(
            insert_position(Some((image.start, image.end)), InsertSide::After),
            InsertPosition::After(image.end)
        );
    }

    #[::core::prelude::v1::test]
    fn insert_before_and_after_image_block() {
        let (before, _) = insert_at_block(2, InsertSide::Before);
        assert_eq!(
            block_slices(&before),
            vec![
                "# 标题",
                "第一段文字。",
                "新插入",
                "![](files/inline/a.png)",
                "[▶ 视频](files/video/x.mp4)",
                "结尾段落。"
            ]
        );
        let (after, _) = insert_at_block(2, InsertSide::After);
        assert_eq!(
            block_slices(&after),
            vec![
                "# 标题",
                "第一段文字。",
                "![](files/inline/a.png)",
                "新插入",
                "[▶ 视频](files/video/x.mp4)",
                "结尾段落。"
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn insert_before_and_after_paragraph_and_video_line() {
        let (before, _) = insert_at_block(1, InsertSide::Before);
        assert_eq!(&block_slices(&before)[1..3], ["新插入", "第一段文字。"]);
        let (after, _) = insert_at_block(1, InsertSide::After);
        assert_eq!(&block_slices(&after)[1..3], ["第一段文字。", "新插入"]);
        let (after_video, _) = insert_at_block(3, InsertSide::After);
        assert_eq!(
            &block_slices(&after_video)[3..5],
            ["[▶ 视频](files/video/x.mp4)", "新插入"]
        );
        let (first, _) = insert_at_block(0, InsertSide::Before);
        assert_eq!(block_slices(&first)[0], "新插入");
        let (last, _) = insert_at_block(4, InsertSide::After);
        assert_eq!(*block_slices(&last).last().unwrap(), "新插入");
    }

    #[::core::prelude::v1::test]
    fn reveal_after_real_insert_and_removal() {
        let (_tmp, backend, id) = open_article(BLOCK_MD);
        let blocks = top_level_block_ranges(BLOCK_MD).unwrap();

        // 中间插入：定位到插入块本身。
        let mid = &blocks[1];
        let item = backend
            .insert_into_article(
                &id,
                insert_position(Some((mid.start, mid.end)), InsertSide::After),
                InsertContent::Text("中间插入".into()),
            )
            .unwrap();
        let md = read_md(&backend, &id);
        let range = body_edit_reveal_range(BodyEditOp::Insert, &[], &item.inserts, &md).unwrap();
        assert_eq!(&md[range], "中间插入");

        // 末尾插入：再插一条，定位新那条而不是旧的。
        let old = item.inserts.clone();
        let item = backend
            .insert_into_article(&id, InsertPosition::End, InsertContent::Text("末尾插入".into()))
            .unwrap();
        let md = read_md(&backend, &id);
        let range = body_edit_reveal_range(BodyEditOp::Insert, &old, &item.inserts, &md).unwrap();
        assert_eq!(&md[range], "末尾插入");

        // 删除中间那条：定位到它后面的块。
        let old = item.inserts.clone();
        let mid_id = old.iter().find(|r| r.markdown == "中间插入").unwrap().id.clone();
        let item = backend.remove_article_insert(&id, &mid_id).unwrap();
        let md = read_md(&backend, &id);
        let range = body_edit_reveal_range(BodyEditOp::Remove, &old, &item.inserts, &md).unwrap();
        assert_eq!(&md[range], "![](files/inline/a.png)");

        // 删除末尾那条：定位到新的最后一块。
        let old = item.inserts.clone();
        let end_id = old[0].id.clone();
        let item = backend.remove_article_insert(&id, &end_id).unwrap();
        let md = read_md(&backend, &id);
        let range = body_edit_reveal_range(BodyEditOp::Remove, &old, &item.inserts, &md).unwrap();
        assert_eq!(&md[range], "结尾段落。");
    }

    /// 已知限制：core 按空行分块，`# 标题\n正文` 这种没有空行隔开的相邻块在 core 看来是一块，
    /// 右键其中的段落「在此段落前插入」会落到整组之前（标题之前）。此测试记录该现状。
    #[::core::prelude::v1::test]
    fn tight_blocks_insert_at_blank_line_group_boundary() {
        let md = "# 标题\n紧跟段落\n\n结尾\n";
        let (_tmp, backend, id) = open_article(md);
        let blocks = top_level_block_ranges(md).unwrap();
        assert_eq!(&md[blocks[1].clone()], "紧跟段落");
        backend
            .insert_into_article(
                &id,
                insert_position(Some((blocks[1].start, blocks[1].end)), InsertSide::Before),
                InsertContent::Text("新插入".into()),
            )
            .unwrap();
        let out = read_md(&backend, &id);
        assert!(out.starts_with("新插入\n\n# 标题\n紧跟段落"), "{out:?}");
    }

    #[::core::prelude::v1::test]
    fn reveal_at_document_start() {
        let (_tmp, backend, id) = open_article(BLOCK_MD);
        let blocks = top_level_block_ranges(BLOCK_MD).unwrap();
        let first = &blocks[0];
        let item = backend
            .insert_into_article(
                &id,
                insert_position(Some((first.start, first.end)), InsertSide::Before),
                InsertContent::Text("开头插入".into()),
            )
            .unwrap();
        let md = read_md(&backend, &id);
        let range = body_edit_reveal_range(BodyEditOp::Insert, &[], &item.inserts, &md).unwrap();
        assert_eq!(range.start, 0);
        assert_eq!(&md[range], "开头插入");
    }
}
