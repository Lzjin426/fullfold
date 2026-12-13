//! 右侧并排信息栏（图库与剪藏共用，Resurf 风格）。
//!
//! - 两个空间都是右侧正常分栏：展开时挤开主内容区，绝不悬浮遮挡。
//! - 单选：预览图、圆角一体式色带（左键复制 HEX / 右键搜相似色）、快捷输出条（复制/Finder/外部打开/导出）、
//!   标题、真正多行自动增高备注、标签与树形文件夹（点主体跳转筛选、点 × 移除归属，绝不误删）、
//!   可编辑/可打开来源链接、极淡圆角属性卡片、EXIF 折叠。
//!   文章条目不显示图库专属色带，也没有封面时不再渲染空灰框。
//! - 多选：真实缩略图叠卡、总体积统计、批量复制/导出/删除、原子批量标签与文件夹归属。
//! - 统一弹窗创建/重命名/删除确认方法。

use crate::api::{Exif, Folder, ItemStatus, Patch};
use crate::bg::Job;
use crate::fake::{fmt_datetime_cn, fmt_num, fmt_size};
use crate::motion::Spring;
use crate::palette::{alpha_mul, hex_to_hsla, mix, transparent};
use crate::ui::menu::list_natural_height;
use crate::ui::metrics;
use crate::ui::widgets::*;
use crate::{AppView, DialogKind, DialogState, EditField, EditInput, Editing, NavSel};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::cell::Cell;
use std::process::Command;
use std::rc::Rc;
use web_time::Instant;

/// 检查器顶部预览图的显示条件：
/// 内嵌详情工作区已经有大画布，检查器不再重复展示同一张图，把空间留给
/// 色板、备注、标签与元数据；普通网格/列表选中素材时照常展示。
pub(crate) fn show_inspector_preview(mode: Option<crate::PreviewMode>) -> bool {
    mode != Some(crate::PreviewMode::Detail)
}

/// 多选操作按钮的最小可读宽度：4 个汉字 52 + 图标 14 + 间距 6 + 左右内边距 12 = 84。
/// 再小会挤掉「完成整理」，再大会把 3 个按钮挤成两行。
const INSP_ACTION_MIN_W: f32 = 84.0;
const INSP_ACTION_GAP: f32 = 6.0;

/// 多选操作按钮按面板可用宽度均衡分行：返回每行按钮数。
///
/// 每行按钮的最小总宽都不超过可用宽度，因此任何窗口宽度下都不会横向溢出、
/// 裁掉最右侧按钮；行内由 `flex_1` 均分剩余宽度。
fn balanced_action_rows(count: usize, avail_w: f32) -> Vec<usize> {
    if count == 0 {
        return Vec::new();
    }
    let mut per_row = 1usize;
    while (per_row + 1) as f32 * INSP_ACTION_MIN_W + per_row as f32 * INSP_ACTION_GAP
        <= avail_w + 0.01
    {
        per_row += 1;
    }
    let row_count = count.div_ceil(per_row);
    let base = count / row_count;
    let extra = count % row_count;
    (0..row_count)
        .map(|i| base + usize::from(i < extra))
        .collect()
}

/// 把操作按钮按均衡分行包成行元素；`flex_wrap` 兜底字体异常变宽的极端情况。
fn wrapped_action_rows(buttons: Vec<Stateful<Div>>) -> Vec<Div> {
    let mut buttons = buttons.into_iter();
    let avail = (crate::INSPECTOR_W - 32.0).max(INSP_ACTION_MIN_W);
    let mut rows = Vec::new();
    for row_len in balanced_action_rows(buttons.len(), avail) {
        let mut row = h_flex().gap(px(INSP_ACTION_GAP)).flex_wrap();
        for _ in 0..row_len {
            if let Some(btn) = buttons.next() {
                row = row.child(btn);
            }
        }
        rows.push(row);
    }
    rows
}

/// EXIF 段是否有任意可展示字段；全空时整段隐藏，不再显示「无 EXIF 数据」占位。
fn exif_has_any(exif: &Exif) -> bool {
    exif.camera.is_some()
        || exif.lens.is_some()
        || exif.taken_at.is_some()
        || exif.iso.is_some()
        || exif.aperture.is_some()
        || exif.shutter.is_some()
        || exif.focal.is_some()
}

/// 预览卡内图片的内圆角。
///
/// 渲染器（gpui-pre）把 `rounded` 作用到「元素框 ∩ 图片内容框」上，再按交集矩形钳制：
/// - 宽图上下留边（内容条高度 < 卡片高）时，圆角落在内容条的角上，会在留边处刻出
///   弧形缺口（底部两角最明显）→ 此时不给图片圆角（0），留白交给卡片自己的色板渐变；
/// - 图片高度贴满或超出卡片（同比例、竖图、4:3 等）时，可见区域就是整个元素框，
///   圆角正好作用在卡片四角 → 给 1px 内圆角，避免直角顶穿外框圆角。
fn preview_image_radius(image_w: u32, image_h: u32, box_w: f32, box_h: f32) -> f32 {
    let image_ratio = image_w.max(1) as f32 / image_h.max(1) as f32;
    let draw_h = box_w / image_ratio;
    if draw_h >= box_h - 0.5 {
        crate::palette::inner_border_radius(crate::palette::RADIUS_CARD, 1.0)
    } else {
        0.0
    }
}

fn open_url_in_browser(url: &str) {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return;
    }
    let normalized = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(&normalized).spawn();
    #[cfg(target_os = "windows")]
    let _ = Command::new("cmd")
        .args(["/C", "start", ""])
        .arg(&normalized)
        .spawn();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = Command::new("xdg-open").arg(&normalized).spawn();
}

impl AppView {
    fn insp_action_btn(&self, key: &str, icon: IconName, label: &str, danger: bool) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        let kind = if danger {
            TextButtonKind::DangerSoft
        } else {
            TextButtonKind::Secondary
        };
        let (_, fg, _) = text_button_style(&p, kind, hover);
        text_button(&p, key, kind, hover)
            .flex_1()
            .h(px(metrics::CONTROL_STD))
            .px(px(6.))
            .gap(px(6.))
            .cursor_pointer()
            .child(icon_el(icon, metrics::ICON_ROW, fg))
            .child(t_body().child(label.to_string()))
    }

    pub fn render_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let width = self.inspector_spring.value.max(0.0);

        let _ = window;
        // 图库与剪藏统一：右侧正常分栏（弹性宽度动画），不是悬浮遮挡层。
        let mut outer = v_flex()
            .relative()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .bg(p.sidebar)
            .when(width > 0.5, |d| d.border_l_1().border_color(p.divider))
            .overflow_hidden();

        if width < 0.5 {
            return outer;
        }

        #[cfg(feature = "devtools")]
        {
            outer = outer.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.inspector_panel.clone(),
            ));
        }

        // —— 顶部栏 ——
        // 只保留「信息」标题：开合统一由顶栏 [|] 开关（及 Ctrl/Cmd+I）承担，
        // 右侧仅留 Windows 窗口控制三键的避让留白，不再放圆圈关闭按钮。
        {
            let header_title = if self.selection.len() > 1 {
                format!("已选 {} 项", self.selection.len())
            } else {
                "信息".to_string()
            };
            outer = outer.child(
                h_flex()
                    .h(px(52.))
                    .px(px(16.))
                    .when(!cfg!(target_os = "macos"), |d| {
                        d.pr(px(16. + crate::WINDOW_CONTROLS_W))
                    })
                    .flex_shrink_0()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .window_control_area(WindowControlArea::Drag)
                            .text_size(px(metrics::TEXT_TITLE_M))
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_height(relative(metrics::LH_TITLE))
                            .text_color(p.text)
                            .child(header_title),
                    ),
            );
        }

        let mut col = v_flex()
            .id("insp-scroll")
            .px(px(16.))
            .pb(px(20.))
            .gap(px(metrics::SPACE_12))
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar();

        if self.selection.is_empty() {
            col = col.child(
                div()
                    .pt(px(40.))
                    .flex()
                    .justify_center()
                    .text_size(px(metrics::TEXT_BODY))
                    .text_color(p.text_tertiary)
                    .child("选择素材以查看详细信息"),
            );
            outer = outer.child(col);
            return outer;
        }

        // 多选模式（修复旧版回收站多选跌落单选分支显示「加载中…」的 Bug）
        if self.selection.len() > 1 {
            col = col.child(self.render_multi_header(window, cx));
            if self.nav == NavSel::Trash {
                let ids_restore = self.selection.clone();
                let ids_purge = self.selection.clone();
                for row in wrapped_action_rows(vec![
                    self.insp_action_btn("multi:restore", IconName::RotateCcw, "恢复", false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("multi:restore", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.bg.send(Job::Restore(ids_restore.clone()));
                            this.show_notice("已恢复选中素材".into());
                            cx.notify();
                        })),
                    self.insp_action_btn("multi:purge", IconName::Trash, "彻底删除", true)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("multi:purge", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_confirm_purge_dialog(ids_purge.clone(), cx);
                        })),
                ]) {
                    col = col.child(row);
                }
            } else {
                let ids_copy = self.selection.clone();
                let ids_exp = self.selection.clone();
                let ids_del = self.selection.clone();
                let ids_file = self.selection.clone();
                let ids_arch = self.selection.clone();
                let ids_unarch = self.selection.clone();
                let n_status = self.selection.len();
                let mut actions = vec![
                    self.insp_action_btn("multi:copy", IconName::Copy, "复制", false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("multi:copy", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, _cx| {
                            this.bg.send(Job::CopyItems(ids_copy.clone()));
                        })),
                    self.insp_action_btn("multi:exp", IconName::Download, "导出", false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("multi:exp", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.export_items(ids_exp.clone(), cx);
                        })),
                ];
                if self.nav == NavSel::Inbox {
                    actions.push(
                        self.insp_action_btn("multi:file", IconName::Check, "完成整理", false)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("multi:file", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener({
                                let ids = ids_file.clone();
                                move |this, _: &ClickEvent, _, cx| {
                                    this.set_status_for(
                                        ids.clone(),
                                        ItemStatus::Filed,
                                        format!("已整理 {n_status} 项"),
                                        cx,
                                    );
                                }
                            })),
                    );
                    actions.push(
                        self.insp_action_btn("multi:archive", IconName::Archive, "归档", false)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("multi:archive", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener({
                                let ids = ids_arch.clone();
                                move |this, _: &ClickEvent, _, cx| {
                                    this.set_status_for(
                                        ids.clone(),
                                        ItemStatus::Archived,
                                        format!("已归档 {n_status} 项"),
                                        cx,
                                    );
                                }
                            })),
                    );
                }
                if self.nav == NavSel::Archived {
                    actions.push(
                        self.insp_action_btn(
                            "multi:unarchive",
                            IconName::ArchiveRestore,
                            "取消归档",
                            false,
                        )
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("multi:unarchive", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener({
                            let ids = ids_unarch.clone();
                            move |this, _: &ClickEvent, _, cx| {
                                this.set_status_for(
                                    ids.clone(),
                                    ItemStatus::Filed,
                                    format!("已取消归档 {n_status} 项"),
                                    cx,
                                );
                            }
                        })),
                    );
                }
                actions.push(
                    self.insp_action_btn("multi:del", IconName::Trash, "删除", true)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("multi:del", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.trash_items(ids_del.clone(), cx);
                        })),
                );
                for row in wrapped_action_rows(actions) {
                    col = col.child(row);
                }
                col = col
                    .child(self.render_tags_section(true, window, cx))
                    .child(self.render_folders_section(true, window, cx));
            }
            outer = outer.child(col);
            return outer;
        }

        // 单选
        let Some((_, item, exif)) = self.sel_item.clone() else {
            col = col.child(
                div()
                    .pt(px(32.))
                    .flex()
                    .justify_center()
                    .text_size(px(metrics::TEXT_BODY))
                    .text_color(p.text_tertiary)
                    .child("加载中…"),
            );
            outer = outer.child(col);
            return outer;
        };

        let exif = exif.unwrap_or_default();
        let is_article = item.kind == crate::api::ItemKind::Article;
        // 文章只有真封面才配预览；没有封面时绝不渲染占位灰框。
        let has_cover = item
            .cover
            .as_deref()
            .map(|cover| !cover.trim().is_empty())
            .unwrap_or(false);
        let preview_visible = show_inspector_preview(self.overlay.as_ref().map(|ov| ov.mode))
            && (!is_article || has_cover);
        let preview_thumb = if preview_visible {
            self.thumb_for(&item.id, 1024)
        } else {
            None
        };
        // 卡片内盒宽高（16px 列内边距 + 1px 边框内）：图片贴满四角时才需要内圆角。
        let preview_img_radius =
            preview_image_radius(item.width, item.height, crate::INSPECTOR_W - 34.0, 182.0);

        // 预览图（详情工作区打开时不重复展示，检查器直接进入色板与元数据）
        let c0 = item
            .palette
            .first()
            .map(|c| hex_to_hsla(c))
            .unwrap_or(p.subtle);
        let c1 = item.palette.get(2).map(|c| hex_to_hsla(c)).unwrap_or(c0);
        let preview_id = item.id.clone();
        if preview_visible {
            #[allow(unused_mut)]
            let mut preview = div()
                .id("insp:preview")
                .relative()
                .w_full()
                .h(px(184.))
                .rounded(px(crate::palette::RADIUS_CARD))
                .bg(mix(c0, c1, 0.35))
                .border_1()
                .border_color(p.card_border)
                .overflow_hidden()
                .cursor_pointer()
                .children(preview_thumb.map(|path| {
                    // 统一等比缩放进 184 高预览框：竖版封面完整显示，留边由色板渐变兜底。
                    // 有留边时图片不给自身圆角（见 preview_image_radius），避免留边上刻出弧形缺口。
                    crate::ui::widgets::asset_img(path.as_path())
                        .size_full()
                        .rounded(px(preview_img_radius))
                        .object_fit(ObjectFit::Contain)
                        .image_cache(&self.image_cache)
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    if let Some(ix) = this.items.iter().position(|i| i.id == preview_id) {
                        this.open_any(ix, window, cx);
                        cx.notify();
                    }
                }));
            #[cfg(feature = "devtools")]
            {
                preview = preview.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.inspector_preview.clone(),
                ));
            }
            col = col.child(preview);
        }

        // 快捷输出栏：文章没有独立原图文件，去掉「复制」避免误复制封面/文件路径；
        // 定位 / 外部打开 / 导出 两个类型都保留。
        {
            let id_copy = item.id.clone();
            let id_finder = item.id.clone();
            let id_open = item.id.clone();
            let id_export = item.id.clone();
            // 四项在固定面板宽度内本就能一行放下；flex_wrap 兜底极窄动画帧与字体异常。
            let mut actions = h_flex().gap(px(5.)).flex_wrap();
            if !is_article {
                actions = actions.child(
                    self.insp_action_btn("insp:act:copy", IconName::Copy, "复制", false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("insp:act:copy", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                            this.bg.send(Job::CopyItems(vec![id_copy.clone()]));
                        })),
                );
            }
            actions = actions
                .child(
                    self.insp_action_btn("insp:act:finder", IconName::FolderOpen, "定位", false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("insp:act:finder", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                            this.bg.send(Job::RevealInFinder(id_finder.clone()));
                        })),
                )
                .child(
                    self.insp_action_btn("insp:act:open", IconName::ExternalLink, "打开", false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("insp:act:open", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                            this.bg.send(Job::OpenExternal(id_open.clone()));
                        })),
                )
                .child(
                    self.insp_action_btn("insp:act:exp", IconName::Download, "导出", false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("insp:act:exp", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.export_items(vec![id_export.clone()], cx);
                        })),
                );
            col = col.child(actions);
        }

        // 一体式圆角色带（左键复制 HEX · 右键按此色搜索相似素材）。
        // 这是图库的「按主色筛选」入口，剪藏文章不显示。
        if !is_article && !item.palette.is_empty() {
            let last_swatch = item.palette.len().min(8).saturating_sub(1);
            let mut pal_block = v_flex().gap(px(metrics::SPACE_6)).child(
                h_flex()
                    .w_full()
                    .h(px(22.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .border_1()
                    .border_color(p.card_border)
                    .overflow_hidden()
                    .children(item.palette.iter().take(8).enumerate().map(|(i, hex)| {
                        let key = format!("pal:{hex}");
                        let hover = self.hover_value(&key);
                        let color = hex_to_hsla(hex);
                        let hex_copy = hex.clone();
                        let hex_search = hex.clone();
                        div()
                            .id(key.clone())
                            .flex_1()
                            .h_full()
                            .bg(mix(color, white(), hover * 0.14))
                            .when(i == 0, |d| {
                                d.rounded_l(px(crate::palette::inner_border_radius(
                                    crate::palette::RADIUS_CONTROL,
                                    1.0,
                                )))
                            })
                            .when(i == last_swatch, |d| {
                                d.rounded_r(px(crate::palette::inner_border_radius(
                                    crate::palette::RADIUS_CONTROL,
                                    1.0,
                                )))
                            })
                            .cursor_pointer()
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.backend_copy_color(&hex_copy, cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    // 右键把该主色作为颜色条件芯片加入唯一条件状态；再右键同色取消。
                                    let added = this.conds.toggle_color(&hex_search);
                                    this.request_query(true);
                                    this.hist_push();
                                    this.show_notice(if added {
                                        format!("已加入颜色条件 {hex_search}")
                                    } else {
                                        format!("已移除颜色条件 {hex_search}")
                                    });
                                    cx.notify();
                                }),
                            )
                    })),
            );
            if let Some((hex, _)) = &self.clipboard_hint {
                pal_block = pal_block.child(
                    div()
                        .text_size(px(metrics::TEXT_CAPTION))
                        .text_color(p.accent)
                        .child(format!("已复制色值 {hex}")),
                );
            } else {
                pal_block = pal_block.child(
                    div()
                        .text_size(px(metrics::TEXT_CAPTION))
                        .text_color(p.text_tertiary)
                        .child("左键复制色值 · 右键按该色筛选相似素材"),
                );
            }
            #[cfg(feature = "devtools")]
            {
                pal_block = pal_block.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.inspector_palette.clone(),
                ));
            }
            col = col.child(pal_block);
        }

        // 标题（点击就地编辑）
        {
            let title_block = if matches!(
                self.editing.as_ref().map(|e| e.field),
                Some(EditField::Title)
            ) {
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .children(self.editing.as_ref().and_then(|ed| match &ed.input {
                        EditInput::Single(st) => Some(Input::new(st)),
                        _ => None,
                    }))
                    .into_any_element()
            } else {
                let title = item.title.clone();
                div()
                    .id("edit-title")
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(metrics::TEXT_TITLE_L))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(relative(metrics::LH_TITLE))
                    .text_color(p.text)
                    .cursor_text()
                    .child(title)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.begin_edit(EditField::Title, window, cx);
                    }))
                    .into_any_element()
            };

            col = col.child(
                h_flex()
                    .gap(px(8.))
                    .items_start()
                    .child(title_block),
            );
        }

        // 多行备注（Enter 换行，Cmd/Ctrl+Enter 或失焦保存）
        {
            let mut note_sec =
                v_flex().gap(px(metrics::SPACE_6)).child(section_label("备注", &p));
            if matches!(self.editing.as_ref().map(|e| e.field), Some(EditField::Note)) {
                if let Some(ed) = &self.editing {
                    if let EditInput::Multi(ta) = &ed.input {
                        note_sec = note_sec.child(Textarea::new(ta)).child(
                            div()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .text_color(p.text_tertiary)
                                .child("回车换行 · Cmd/Ctrl + Enter 或点外部保存"),
                        );
                    }
                }
            } else {
                let is_empty = item.note.is_empty();
                let note_text = if is_empty {
                    "点击添加多行备注…".to_string()
                } else {
                    item.note.clone()
                };
                note_sec = note_sec.child(
                    div()
                        .id("edit-note")
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(crate::palette::RADIUS_CONTROL))
                        .bg(p.subtle)
                        .text_size(px(metrics::TEXT_BODY))
                        .line_height(relative(metrics::LH_BODY))
                        .text_color(if is_empty {
                            p.text_tertiary
                        } else {
                            p.text_secondary
                        })
                        .cursor_text()
                        .child(note_text)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.begin_edit(EditField::Note, window, cx);
                        })),
                );
            }
            col = col.child(note_sec);
        }

        // 来源链接（支持原地编辑 + 一键在浏览器打开）
        {
            let mut url_sec =
                v_flex().gap(px(metrics::SPACE_6)).child(section_label("来源链接", &p));
            if matches!(
                self.editing.as_ref().map(|e| e.field),
                Some(EditField::SourceUrl)
            ) {
                if let Some(ed) = &self.editing {
                    if let EditInput::Single(st) = &ed.input {
                        url_sec = url_sec.child(Input::new(st));
                    }
                }
            } else {
                let url_opt = item.source_url.clone().filter(|u| !u.trim().is_empty());
                let open_hover = self.hover_value("insp:url-open");
                url_sec = url_sec.child(
                    h_flex()
                        .w_full()
                        .min_h(px(metrics::CONTROL_STD))
                        .px(px(10.))
                        .py(px(5.))
                        .gap(px(6.))
                        .rounded(px(crate::palette::RADIUS_CONTROL))
                        .bg(p.subtle)
                        .items_center()
                        .child(
                            div()
                                .id("edit-url")
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(metrics::TEXT_BODY))
                                .text_color(if url_opt.is_some() {
                                    p.accent
                                } else {
                                    p.text_tertiary
                                })
                                .text_ellipsis()
                                .cursor_text()
                                .child(
                                    url_opt
                                        .clone()
                                        .unwrap_or_else(|| "点击添加网页来源链接…".into()),
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.begin_edit(EditField::SourceUrl, window, cx);
                                })),
                        )
                        .children(url_opt.map(|u| {
                            div()
                                .id("insp:url-open")
                                .w(px(24.))
                                .h(px(24.))
                                .rounded(px(crate::palette::RADIUS_CONTROL))
                                .bg(alpha_mul(p.hover, open_hover))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .child(icon_el(
                                    IconName::ExternalLink,
                                    metrics::ICON_ROW,
                                    p.accent,
                                ))
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target(
                                        "insp:url-open",
                                        if *h { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(move |_, _, _| {
                                    open_url_in_browser(&u);
                                })
                        })),
                );
            }
            col = col.child(url_sec);
        }

        // 标签 & 文件夹（点主体跳转视图，点 × 移除归属）
        col = col.child(self.render_tags_section(false, window, cx));
        col = col.child(self.render_folders_section(false, window, cx));

        // 详细信息卡片（按 文章 / 图片 区分，文章不再错误显示 0×0 与 EXIF）
        if item.kind == crate::api::ItemKind::Article {
            let mut info_card = v_flex()
                .w_full()
                .p(px(12.))
                .gap(px(metrics::SPACE_8))
                .rounded(px(crate::palette::RADIUS_CARD))
                .bg(p.raised)
                .border_1()
                .border_color(p.card_border)
                .child(self.detail_row("类型", "网页文章".into()))
                .child(self.detail_row(
                    "状态",
                    if item.read {
                        "已读".into()
                    } else {
                        "未读".into()
                    },
                ));
            if let Some(author) = item.author.as_deref().filter(|s| !s.trim().is_empty()) {
                info_card = info_card.child(self.detail_row("作者", author.to_string()));
            }
            if let Some(date) = item.published_at.as_deref().filter(|s| !s.trim().is_empty()) {
                info_card = info_card.child(self.detail_row("发布于", date.to_string()));
            }
            if item.reading_min > 0 {
                info_card = info_card.child(self.detail_row("阅读时长", format!("{} 分钟", item.reading_min)));
            }
            info_card = info_card
                .child(self.detail_row("划词标注", format!("{} 条", item.highlights.len())))
                .child(self.detail_row("正文大小", fmt_size(item.bytes)))
                .child(self.detail_row("添加于", fmt_datetime_cn(item.added_at)));
            if !item.failed_images.is_empty() {
                info_card = info_card.child(self.detail_row(
                    "未本地化图",
                    format!("{} 张", item.failed_images.len()),
                ));
            }
            col = col.child(
                v_flex()
                    .mt(px(metrics::SPACE_4))
                    .gap(px(metrics::SPACE_8))
                    .child(section_label("文章信息", &p))
                    .child(info_card),
            );
        } else {
            let mut info_card = v_flex()
                .w_full()
                .p(px(12.))
                .gap(px(metrics::SPACE_8))
                .rounded(px(crate::palette::RADIUS_CARD))
                .bg(p.raised)
                .border_1()
                .border_color(p.card_border)
                .child(self.detail_row("类型", item.ext.to_uppercase()));
            // 图片也可能带作者（Unsplash/小红书等）：非空才占一行，空白不浪费高度。
            if let Some(author) = image_author(item.author.as_deref()) {
                info_card = info_card.child(self.detail_row("作者", author.to_string()));
            }
            info_card = info_card
                .child(self.detail_row("尺寸", format!("{} × {}", item.width, item.height)))
                .child(self.detail_row("大小", fmt_size(item.bytes)))
                .child(self.detail_row("文件名", item.original_filename.clone()))
                .child(self.detail_row("添加于", fmt_datetime_cn(item.added_at)));
            if let Some(path) = &item.source_path {
                info_card = info_card.child(self.detail_row("原路径", path.clone()));
            }
            col = col.child(
                v_flex()
                    .mt(px(metrics::SPACE_4))
                    .gap(px(metrics::SPACE_8))
                    .child(section_label("详细信息", &p))
                    .child(info_card),
            );

            // EXIF 折叠（仅图片且至少有一个字段时显示；全空整段隐藏，不留占位与大空隙）
            if exif_has_any(&exif) {
                let key = "insp:exif";
                let hover = self.hover_value(key);
                let open = self.exif_open;
                let mut exif_sec = v_flex().gap(px(metrics::SPACE_8)).child(
                    h_flex()
                        .id(key)
                        .h(px(28.))
                        .px(px(6.))
                        .rounded(px(crate::palette::RADIUS_CONTROL))
                        .bg(alpha_mul(p.hover, hover))
                        .gap(px(6.))
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .child(section_label("EXIF 拍摄参数", &p))
                        .child(icon_el(
                            if open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            },
                            metrics::ICON_ROW,
                            mix(p.text_tertiary, p.text_secondary, hover),
                        ))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("insp:exif", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.exif_open = !this.exif_open;
                            cx.notify();
                        })),
                );
                if open {
                    let mut card = v_flex()
                        .w_full()
                        .p(px(12.))
                        .gap(px(metrics::SPACE_8))
                        .rounded(px(crate::palette::RADIUS_CARD))
                        .bg(p.raised)
                        .border_1()
                        .border_color(p.card_border);
                    if let Some(v) = &exif.camera {
                        card = card.child(self.detail_row("相机", v.clone()));
                    }
                    if let Some(v) = &exif.lens {
                        card = card.child(self.detail_row("镜头", v.clone()));
                    }
                    if let Some(v) = &exif.taken_at {
                        card = card.child(self.detail_row("拍摄于", v.clone()));
                    }
                    if let Some(v) = exif.iso {
                        card = card.child(self.detail_row("ISO", v.to_string()));
                    }
                    if let Some(v) = &exif.aperture {
                        card = card.child(self.detail_row("光圈", v.clone()));
                    }
                    if let Some(v) = &exif.shutter {
                        card = card.child(self.detail_row("快门", v.clone()));
                    }
                    if let Some(v) = &exif.focal {
                        card = card.child(self.detail_row("焦距", v.clone()));
                    }
                    exif_sec = exif_sec.child(card);
                }
                col = col.child(exif_sec);
            }
        }

        outer = outer.child(col);
        let _ = window;
        outer
    }

    fn detail_row(&self, label: &str, value: String) -> Div {
        let p = self.palette;
        h_flex()
            .gap(px(8.))
            .items_start()
            .child(
                div()
                    .w(px(56.))
                    .flex_shrink_0()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_tertiary)
                    .child(label.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(metrics::TEXT_BODY))
                    .text_color(p.text_secondary)
                    .text_ellipsis()
                    .child(value),
            )
    }

    fn render_multi_header(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let preview_items: Vec<(String, Hsla)> = self
            .sel_items
            .iter()
            .take(4)
            .map(|item| {
                let color = item
                    .palette
                    .first()
                    .map(|c| hex_to_hsla(c))
                    .unwrap_or(p.subtle);
                (item.id.clone(), color)
            })
            .collect();
        let total_bytes: u64 = self.sel_items.iter().map(|i| i.bytes).sum();

        let mut thumbs = div().relative().h(px(68.)).w_full();
        for (i, (id, color)) in preview_items.into_iter().enumerate() {
            let thumb = self.thumb_for(&id, 512);
            let has_thumb = thumb.is_some();
            thumbs = thumbs.child(
                div()
                    .absolute()
                    .left(px(i as f32 * 22.))
                    .top(px(i as f32 * 2.))
                    .w(px(56.))
                    .h(px(56.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    // 有图时不再垫占位底色，避免圆角边缘透出一圈颜色。
                    .when(!has_thumb, |d| d.bg(color))
                    .border_2()
                    .border_color(p.canvas)
                    .shadow(pill_shadow(p.is_dark))
                    .overflow_hidden()
                    .children(thumb.map(|path| {
                        crate::ui::widgets::asset_img(path.as_path())
                            .size_full()
                            // 外框 8 + border 2：内图 6 才能完全落在边框以内。
                            .rounded(px(crate::palette::inner_border_radius(
                                crate::palette::RADIUS_CONTROL,
                                2.0,
                            )))
                            .object_fit(ObjectFit::Cover)
                            .image_cache(&self.image_cache)
                    })),
            );
        }

        v_flex()
            .gap(px(metrics::SPACE_8))
            .child(thumbs)
            .child(
                div()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_tertiary)
                    .child(format!(
                        "共 {} 项 · 总大小 {}",
                        self.selection.len(),
                        fmt_size(total_bytes)
                    )),
            )
    }

    fn render_tags_section(
        &mut self,
        batch: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let mut sec =
            v_flex().gap(px(metrics::SPACE_8)).child(section_label("标签", &p));

        let mut current: Vec<String> = Vec::new();
        if batch {
            if let Some(first) = self.sel_items.first() {
                for t in &first.tags {
                    if self.sel_items.iter().all(|i| i.tags.contains(t)) {
                        current.push(t.clone());
                    }
                }
            }
        } else if let Some((_, item, _)) = &self.sel_item {
            current = item.tags.clone();
        }

        let mut row = h_flex().gap(px(6.)).flex_wrap().items_center();
        if current.is_empty() {
            row = row.child(
                div()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child("无标签"),
            );
        }
        for tag in &current {
            let tag_jump = tag.clone();
            let tag_rm = tag.clone();
            let key = format!("pill:tag:{tag}");
            let rm_key = format!("pill:tag:rm:{tag}");
            let hover = self.hover_value(&key);
            let rm_hover = self.hover_value(&rm_key);
            row = row.child(
                h_flex()
                    .id(key.clone())
                    .h(px(26.))
                    .pl(px(10.))
                    .pr(px(6.))
                    .gap(px(6.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(mix(p.subtle, p.hover, hover * 0.5))
                    .border_1()
                    .border_color(alpha_mul(p.border, hover))
                    .items_center()
                    .child(
                        div()
                            .id(format!("pill:tag:go:{tag}"))
                            .text_size(px(metrics::TEXT_BODY))
                            .text_color(p.text_secondary)
                            .cursor_pointer()
                            .child(format!("#{tag}"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.set_nav(NavSel::Tag(tag_jump.clone()), window, cx);
                            })),
                    )
                    .child(
                        div()
                            .id(rm_key.clone())
                            .w(px(18.))
                            .h(px(18.))
                            .rounded(px(crate::palette::RADIUS_PILL))
                            .bg(alpha_mul(p.hover, rm_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::X, metrics::ICON_INLINE, p.text_tertiary))
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&rm_key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if batch {
                                    this.batch_toggle_tag(&tag_rm, cx);
                                } else {
                                    this.toggle_tag(&tag_rm, cx);
                                }
                            })),
                    )
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    })),
            );
        }

        {
            let key = "pill:tag:add";
            let hover = self.hover_value(key);
            row = row.child(
                div()
                    .id(key)
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(if self.tag_picker_open {
                        p.accent_soft
                    } else {
                        mix(p.subtle, p.hover, hover)
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(
                        IconName::Plus,
                        metrics::ICON_ROW,
                        if self.tag_picker_open {
                            p.accent
                        } else {
                            p.text_secondary
                        },
                    ))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("pill:tag:add", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.tag_picker_open = !this.tag_picker_open;
                        this.folder_picker_open = false;
                        cx.notify();
                    })),
            );
        }
        sec = sec.child(row);

        if self.tag_picker_open {
            let mut picker = v_flex()
                .p(px(6.))
                .gap(px(2.))
                .rounded(px(crate::palette::RADIUS_CARD))
                .bg(p.raised)
                .border_1()
                .border_color(p.border);

            let tag_editing =
                matches!(self.editing.as_ref().map(|e| e.field), Some(EditField::Tag));
            if tag_editing {
                if let Some(ed) = &self.editing {
                    if let EditInput::Single(st) = &ed.input {
                        picker = picker.child(Input::new(st));
                    }
                }
            } else {
                picker = picker.child(
                    div()
                        .id("pick:tag:new")
                        .h(px(28.))
                        .px(px(6.))
                        .rounded(px(crate::palette::RADIUS_CONTROL))
                        .flex()
                        .items_center()
                        .cursor_text()
                        .text_size(px(metrics::TEXT_BODY))
                        .text_color(p.accent)
                        .child("＋ 新建标签…")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.begin_edit(EditField::Tag, window, cx);
                            cx.notify();
                        })),
                );
            }

            let tags = self.tags.clone();
            let mut list = v_flex().id("pick-scroll").gap(px(1.));
            for tc in &tags {
                let key = format!("pick:tag:{}", tc.name);
                let hover = self.hover_value(&key);
                let checked = current.iter().any(|t| t == &tc.name);
                let name = tc.name.clone();
                let p2 = self.palette;
                list = list.child(
                    h_flex()
                        .id(key.clone())
                        .h(px(28.))
                        .px(px(6.))
                        .rounded(px(crate::palette::RADIUS_CONTROL))
                        .gap(px(6.))
                        .items_center()
                        .bg(if hover > 0.001 {
                            alpha_mul(p2.hover, hover)
                        } else {
                            transparent()
                        })
                        .cursor_pointer()
                        .text_size(px(metrics::TEXT_BODY))
                        .text_color(if checked { p2.text } else { p2.text_secondary })
                        .child(format!("#{}", tc.name))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .text_color(p2.text_tertiary)
                                .child(fmt_num(tc.count)),
                        )
                        .when(checked, |d| {
                            d.child(icon_el(IconName::Check, metrics::ICON_ROW, p2.accent))
                        })
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if batch {
                                this.batch_toggle_tag(&name, cx);
                            } else {
                                this.toggle_tag(&name, cx);
                            }
                        })),
                );
            }
            // 短列表不挂滚动：Scrollable 的外壳会把列表撑到 max_h 留白。
            let natural = list_natural_height(tags.len(), 28.0, 1.0);
            picker = picker.child(if natural > 192.0 {
                list.max_h(px(192.)).overflow_y_scrollbar().into_any_element()
            } else {
                list.into_any_element()
            });
            sec = sec.child(picker);
        }
        // 标签组是「归属」块的起点：比组内间距多 4px，形成组间呼吸。
        sec.mt(px(metrics::SPACE_4))
    }

    fn render_folders_section(
        &mut self,
        batch: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let mut sec =
            v_flex().gap(px(metrics::SPACE_8)).child(section_label("文件夹", &p));

        let mut current: Vec<String> = Vec::new();
        if batch {
            if let Some(first) = self.sel_items.first() {
                for f in &first.folders {
                    if self.sel_items.iter().all(|i| i.folders.contains(f)) {
                        current.push(f.clone());
                    }
                }
            }
        } else if let Some((_, item, _)) = &self.sel_item {
            current = item.folders.clone();
        }

        let mut row = h_flex().gap(px(6.)).flex_wrap().items_center();
        if current.is_empty() {
            row = row.child(
                div()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child("未分类"),
            );
        }
        for fid in &current {
            let name = self
                .folders
                .iter()
                .find(|f| &f.id == fid)
                .map(|f| f.name.clone())
                .unwrap_or_else(|| fid.clone());
            let fid_jump = fid.clone();
            let fid_rm = fid.clone();
            let key = format!("pill:folder:{fid}");
            let rm_key = format!("pill:folder:rm:{fid}");
            let hover = self.hover_value(&key);
            let rm_hover = self.hover_value(&rm_key);
            let tint = crate::folder_tint_for(&self.folders, fid);
            row = row.child(
                h_flex()
                    .id(key.clone())
                    .h(px(26.))
                    .pl(px(9.))
                    .pr(px(6.))
                    .gap(px(6.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(mix(p.subtle, p.hover, hover * 0.5))
                    .border_1()
                    .border_color(alpha_mul(p.border, hover))
                    .items_center()
                    .child(
                        h_flex()
                            .id(format!("pill:folder:go:{fid}"))
                            .gap(px(6.))
                            .items_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::Folder, metrics::ICON_ROW, tint))
                            .child(
                                div()
                                    .text_size(px(metrics::TEXT_BODY))
                                    .text_color(p.text_secondary)
                                    .child(name),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.set_nav(NavSel::Folder(fid_jump.clone()), window, cx);
                            })),
                    )
                    .child(
                        div()
                            .id(rm_key.clone())
                            .w(px(18.))
                            .h(px(18.))
                            .rounded(px(crate::palette::RADIUS_PILL))
                            .bg(alpha_mul(p.hover, rm_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::X, metrics::ICON_INLINE, p.text_tertiary))
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&rm_key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if batch {
                                    this.batch_toggle_folder(&fid_rm, cx);
                                } else {
                                    this.toggle_folder(&fid_rm, cx);
                                }
                            })),
                    )
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    })),
            );
        }

        {
            let key = "pill:folder:add";
            let hover = self.hover_value(key);
            row = row.child(
                div()
                    .id(key)
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(if self.folder_picker_open {
                        p.accent_soft
                    } else {
                        mix(p.subtle, p.hover, hover)
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(
                        IconName::Plus,
                        metrics::ICON_ROW,
                        if self.folder_picker_open {
                            p.accent
                        } else {
                            p.text_secondary
                        },
                    ))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("pill:folder:add", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.folder_picker_open = !this.folder_picker_open;
                        this.tag_picker_open = false;
                        cx.notify();
                    })),
            );
        }
        sec = sec.child(row);

        if self.folder_picker_open {
            // 保留树形层级缩进展示文件夹列表
            let folders = self.folders.clone();
            let mut tree: Vec<(String, String, usize, usize)> = Vec::new();
            fn walk(
                folders: &[Folder],
                parent: Option<&str>,
                depth: usize,
                out: &mut Vec<(String, String, usize, usize)>,
            ) {
                for f in folders.iter().filter(|f| f.parent.as_deref() == parent) {
                    out.push((f.id.clone(), f.name.clone(), depth, f.item_count));
                    walk(folders, Some(f.id.as_str()), depth + 1, out);
                }
            }
            walk(&folders, None, 0, &mut tree);

            // 短列表不挂滚动：列表内边距 6 上下共 12px，超过 180 才限高。
            let folder_rows = tree.len();
            let mut list = v_flex()
                .id("pick-folder-scroll")
                .p(px(6.))
                .gap(px(1.))
                .rounded(px(crate::palette::RADIUS_CARD))
                .bg(p.raised)
                .border_1()
                .border_color(p.border);
            for (fid, name, depth, count) in tree {
                let key = format!("pick:folder:{fid}");
                let hover = self.hover_value(&key);
                let checked = current.contains(&fid);
                let tint = crate::folder_tint_for(&folders, &fid);
                let p2 = self.palette;
                let pad_left = 6.0 + depth as f32 * 14.0;
                list = list.child(
                    h_flex()
                        .id(key.clone())
                        .h(px(28.))
                        .pl(px(pad_left))
                        .pr(px(6.))
                        .rounded(px(crate::palette::RADIUS_CONTROL))
                        .gap(px(6.))
                        .items_center()
                        .bg(if hover > 0.001 {
                            alpha_mul(p2.hover, hover)
                        } else {
                            transparent()
                        })
                        .cursor_pointer()
                        .text_size(px(metrics::TEXT_BODY))
                        .text_color(if checked { p2.text } else { p2.text_secondary })
                        .child(icon_el(IconName::Folder, metrics::ICON_ROW, tint))
                        .child(div().flex_1().min_w(px(0.)).text_ellipsis().child(name))
                        .when(count > 0, |d| {
                            d.child(
                                div()
                                    .text_size(px(metrics::TEXT_CAPTION))
                                    .text_color(p2.text_tertiary)
                                    .child(fmt_num(count)),
                            )
                        })
                        .when(checked, |d| {
                            d.child(icon_el(IconName::Check, metrics::ICON_ROW, p2.accent))
                        })
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if batch {
                                this.batch_toggle_folder(&fid, cx);
                            } else {
                                this.toggle_folder(&fid, cx);
                            }
                        })),
                );
            }
            let natural = 12.0 + list_natural_height(folder_rows, 28.0, 1.0);
            sec = sec.child(if natural > 192.0 {
                list.max_h(px(192.)).overflow_y_scrollbar().into_any_element()
            } else {
                list.into_any_element()
            });
        }
        sec
    }

    // ---------- 行为 ----------

    pub fn backend_copy_color(&mut self, hex: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(hex.to_string()));
        self.clipboard_hint = Some((hex.to_string(), Instant::now()));
        cx.notify();
    }

    pub fn begin_edit(&mut self, field: EditField, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            return;
        }
        let is_tag = matches!(field, EditField::Tag);
        if self.sel_item.is_none() && !(is_tag && !self.selection.is_empty()) {
            return;
        }
        let current = match (&self.sel_item, field) {
            (Some((_, item, _)), EditField::Title) => item.title.clone(),
            (Some((_, item, _)), EditField::Note) => item.note.clone(),
            (Some((_, item, _)), EditField::SourceUrl) => {
                item.source_url.clone().unwrap_or_default()
            }
            _ => String::new(),
        };

        if matches!(field, EditField::Note) {
            let ta = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("输入多行备注…")
                    .auto_grow(3, 8)
            });
            ta.update(cx, |state, cx| {
                state.set_value(current, window, cx);
            });
            let focus = ta.read(cx).focus_handle(cx);
            focus.focus(window, cx);
            let sub = cx.subscribe_in(&ta, window, move |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Blur) {
                    this.commit_edit(window, cx);
                    cx.notify();
                }
            });
            self.editing = Some(Editing {
                field,
                input: EditInput::Multi(ta),
                _sub: sub,
            });
        } else {
            let input = cx.new(|cx| InputState::new(window, cx));
            input.update(cx, |state, cx| {
                state.set_value(current, window, cx);
            });
            let focus = input.read(cx).focus_handle(cx);
            focus.focus(window, cx);
            let sub =
                cx.subscribe_in(&input, window, move |this, _, ev: &InputEvent, window, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        this.commit_edit(window, cx);
                        cx.notify();
                    }
                });
            self.editing = Some(Editing {
                field,
                input: EditInput::Single(input),
                _sub: sub,
            });
        }
        cx.notify();
    }

    pub fn commit_edit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = self.editing.take() else {
            return;
        };
        let value = match &ed.input {
            EditInput::Single(st) => st.read(cx).value().to_string(),
            EditInput::Multi(ta) => ta.read(cx).value().to_string(),
        };
        if matches!(ed.field, EditField::Tag) {
            self.tag_picker_open = false;
            let tag_val = value.trim().to_string();
            if tag_val.is_empty() {
                return;
            }
            let patch = Patch {
                add_tags: vec![tag_val],
                ..Default::default()
            };
            if self.selection.len() > 1 {
                let ids = self.selection.clone();
                self.bg.send(Job::PatchMany { ids, patch });
            } else if let Some((id, _, _)) = self.sel_item.clone() {
                self.bg.send(Job::Patch { id, patch });
            }
            return;
        }
        let Some((id, _, _)) = self.sel_item.clone() else {
            return;
        };
        let patch = match ed.field {
            EditField::Title => Patch {
                title: Some(value),
                ..Default::default()
            },
            EditField::Note => Patch {
                note: Some(value),
                ..Default::default()
            },
            EditField::SourceUrl => Patch {
                source_url: Some(value),
                ..Default::default()
            },
            EditField::Tag => return,
        };
        self.bg.send(Job::Patch { id, patch });
    }

    fn toggle_tag(&mut self, tag: &str, cx: &mut Context<Self>) {
        let Some((id, item, _)) = self.sel_item.clone() else {
            return;
        };
        let has = item.tags.iter().any(|t| t == tag);
        let patch = if has {
            Patch {
                remove_tags: vec![tag.to_string()],
                ..Default::default()
            }
        } else {
            Patch {
                add_tags: vec![tag.to_string()],
                ..Default::default()
            }
        };
        self.bg.send(Job::Patch { id, patch });
        cx.notify();
    }

    fn toggle_folder(&mut self, fid: &str, cx: &mut Context<Self>) {
        let Some((id, item, _)) = self.sel_item.clone() else {
            return;
        };
        let has = item.folders.iter().any(|f| f == fid);
        let patch = if has {
            Patch {
                remove_folders: vec![fid.to_string()],
                ..Default::default()
            }
        } else {
            Patch {
                add_folders: vec![fid.to_string()],
                ..Default::default()
            }
        };
        self.bg.send(Job::Patch { id, patch });
        cx.notify();
    }

    fn batch_toggle_tag(&mut self, tag: &str, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.selection.clone();
        let all_have = !self.sel_items.is_empty()
            && self
                .sel_items
                .iter()
                .all(|i| i.tags.iter().any(|t| t == tag));
        let patch = if all_have {
            Patch {
                remove_tags: vec![tag.to_string()],
                ..Default::default()
            }
        } else {
            Patch {
                add_tags: vec![tag.to_string()],
                ..Default::default()
            }
        };
        self.bg.send(Job::PatchMany { ids, patch });
        cx.notify();
    }

    /// 原子批量更新文件夹（使用新增的 add_folders / remove_folders，彻底修掉旧版 UI 不同步 Bug）
    fn batch_toggle_folder(&mut self, fid: &str, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.selection.clone();
        let all_have = !self.sel_items.is_empty()
            && self
                .sel_items
                .iter()
                .all(|i| i.folders.iter().any(|f| f == fid));
        let patch = if all_have {
            Patch {
                remove_folders: vec![fid.to_string()],
                ..Default::default()
            }
        } else {
            Patch {
                add_folders: vec![fid.to_string()],
                ..Default::default()
            }
        };
        self.bg.send(Job::PatchMany { ids, patch });
        cx.notify();
    }

    // ---------- 统一弹窗（新建/重命名/删除确认/回收站确认） ----------

    pub fn open_new_folder_dialog(
        &mut self,
        parent: Option<String>,
        parent_name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let placeholder = if parent.is_some() {
            "输入子文件夹名称…"
        } else {
            "输入文件夹名称…"
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let sub = cx.subscribe_in(&input, window, move |this, _, ev: &InputEvent, _, cx| {
            match ev {
                InputEvent::Focus => {
                    if let Some(d) = &mut this.dialog {
                        d.input_focused = true;
                    }
                    cx.notify();
                }
                InputEvent::Blur => {
                    if let Some(d) = &mut this.dialog {
                        d.input_focused = false;
                    }
                    cx.notify();
                }
                _ => {}
            }
        });
        let observe = cx.observe(&input, |_, _, cx| cx.notify());
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.dialog = Some(DialogState {
            kind: DialogKind::NewFolder {
                parent,
                parent_name,
            },
            input: Some(input),
            _sub: Some(sub),
            _observe: Some(observe),
            input_focused: true,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
        });
        cx.notify();
    }

    pub fn open_rename_folder_dialog(
        &mut self,
        id: String,
        old_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("输入新名称…"));
        input.update(cx, |state, cx| {
            state.set_value(old_name.clone(), window, cx);
        });
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let sub = cx.subscribe_in(&input, window, move |this, _, ev: &InputEvent, _, cx| {
            match ev {
                InputEvent::Focus => {
                    if let Some(d) = &mut this.dialog {
                        d.input_focused = true;
                    }
                    cx.notify();
                }
                InputEvent::Blur => {
                    if let Some(d) = &mut this.dialog {
                        d.input_focused = false;
                    }
                    cx.notify();
                }
                _ => {}
            }
        });
        let observe = cx.observe(&input, |_, _, cx| cx.notify());
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.dialog = Some(DialogState {
            kind: DialogKind::RenameFolder {
                id,
                old_name,
            },
            input: Some(input),
            _sub: Some(sub),
            _observe: Some(observe),
            input_focused: true,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
        });
        cx.notify();
    }

    pub fn open_confirm_delete_folder_dialog(
        &mut self,
        id: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.dialog = Some(DialogState {
            kind: DialogKind::ConfirmDeleteFolder { id, name },
            input: None,
            _sub: None,
            _observe: None,
            input_focused: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
        });
        cx.notify();
    }

    pub fn open_new_tag_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("输入标签名（无需 #）…")
        });
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
            match ev {
                InputEvent::Focus => {
                    if let Some(d) = &mut this.dialog {
                        d.input_focused = true;
                    }
                    cx.notify();
                }
                InputEvent::Blur => {
                    if let Some(d) = &mut this.dialog {
                        d.input_focused = false;
                    }
                    cx.notify();
                }
                _ => {}
            }
        });
        let observe = cx.observe(&input, |_, _, cx| cx.notify());
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.dialog = Some(DialogState {
            kind: DialogKind::NewTag,
            input: Some(input),
            _sub: Some(sub),
            _observe: Some(observe),
            input_focused: true,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
        });
        cx.notify();
    }

    pub fn open_confirm_delete_tag_dialog(&mut self, name: String, cx: &mut Context<Self>) {
        self.context_menu = None;
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.dialog = Some(DialogState {
            kind: DialogKind::ConfirmDeleteTag { name },
            input: None,
            _sub: None,
            _observe: None,
            input_focused: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
        });
        cx.notify();
    }

    pub fn open_confirm_empty_trash_dialog(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.dialog = Some(DialogState {
            kind: DialogKind::ConfirmEmptyTrash,
            input: None,
            _sub: None,
            _observe: None,
            input_focused: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
        });
        cx.notify();
    }

    pub fn open_confirm_purge_dialog(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        self.context_menu = None;
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.dialog = Some(DialogState {
            kind: DialogKind::ConfirmPurge(ids),
            input: None,
            _sub: None,
            _observe: None,
            input_focused: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
        });
        cx.notify();
    }

    fn close_dialog(&mut self) {
        if let Some(d) = &mut self.dialog {
            d.closing = true;
            d.anim.set(0.0);
        }
    }

    pub(crate) fn cancel_dialog(&mut self, cx: &mut Context<Self>) {
        self.close_dialog();
        cx.notify();
    }

    pub(crate) fn confirm_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &self.dialog else { return };
        // 关闭动画已经开始：重复按键或点击即使同帧到达，也只允许第一次提交，
        // 第二次直接丢弃，避免后端建出两个同名文件夹。
        if d.closing {
            return;
        }
        let validation = self.dialog_validation(cx);
        // 空输入、重名、含斜杠或保持原名：Enter/点击都不关闭弹窗。
        if !validation.can_confirm {
            return;
        }
        let kind = d.kind.clone();
        let text = validation.value;

        let scope = self.space.scope();
        match kind {
            DialogKind::NewFolder { parent, .. } => {
                if !text.is_empty() {
                    if let Some(p) = &parent {
                        self.collapsed_folders.remove(p);
                    }
                    self.bg.send(Job::CreateFolder {
                        name: text,
                        parent,
                        scope,
                    });
                }
            }
            DialogKind::NewTag => {
                if !text.is_empty() {
                    self.bg.send(Job::CreateTag {
                        name: text.clone(),
                        scope,
                    });
                    self.show_notice(format!("已新建标签 #{text}"));
                }
            }
            DialogKind::ConfirmDeleteTag { name } => {
                if self.nav == NavSel::Tag(name.clone()) {
                    self.nav = NavSel::All;
                    self.reset_scroll_pending = true;
                }
                self.conds.tags.retain(|t| t != &name);
                self.bg.send(Job::DeleteTag {
                    name: name.clone(),
                    scope,
                });
                self.show_notice(format!("已删除标签 #{name}"));
            }
            DialogKind::RenameFolder { id, .. } => {
                self.bg.send(Job::RenameFolder { id, name: text });
            }
            DialogKind::ConfirmDeleteFolder { id, name } => {
                self.pending_deleted_folder = Some(id.clone());
                self.bg.send(Job::DeleteFolder(id));
                self.show_notice(format!("已删除文件夹「{name}」（图片保留在图库中）"));
            }
            DialogKind::ConfirmEmptyTrash => {
                self.bg.send(Job::EmptyTrash);
                self.show_notice("已清空回收站".into());
            }
            DialogKind::ConfirmPurge(ids) => {
                let n = ids.len();
                self.bg.send(Job::Purge(ids));
                self.show_notice(format!("已彻底删除 {n} 项素材"));
            }
        }
        self.close_dialog();
        cx.notify();
    }
}


/// 图片详情里的作者行：去除首尾空白后为空则不展示（不占高度）。
fn image_author(author: Option<&str>) -> Option<&str> {
    author.map(str::trim).filter(|author| !author.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn image_author_hides_blank_values() {
        assert_eq!(image_author(Some("Jane Doe")), Some("Jane Doe"));
        assert_eq!(image_author(Some("   ")), None);
        assert_eq!(image_author(None), None);
    }

    #[::core::prelude::v1::test]
    fn exif_section_hides_only_when_every_field_is_empty() {
        let empty = Exif::default();
        assert!(!exif_has_any(&empty), "全空必须整段隐藏");
        // 任意一个字段有值都必须照常展示。
        let cases: Vec<Exif> = vec![
            Exif {
                camera: Some("Canon EOS R6".into()),
                ..Default::default()
            },
            Exif {
                lens: Some("RF 35mm F1.8".into()),
                ..Default::default()
            },
            Exif {
                taken_at: Some("2026-10-07 15:55".into()),
                ..Default::default()
            },
            Exif {
                iso: Some(400),
                ..Default::default()
            },
            Exif {
                aperture: Some("f/2.8".into()),
                ..Default::default()
            },
            Exif {
                shutter: Some("1/250 s".into()),
                ..Default::default()
            },
            Exif {
                focal: Some("35 mm".into()),
                ..Default::default()
            },
        ];
        for exif in cases {
            assert!(exif_has_any(&exif), "{exif:?} 不应隐藏");
        }
    }

    #[::core::prelude::v1::test]
    fn preview_image_radius_only_when_content_reaches_card_corners() {
        // 卡片内盒：308 − 2×16 − 2×1 边框 = 274 × 182。渲染器按宽度铺满、高度随比例：
        // 内容高度 < 卡片高（上下留边）时圆角会刻在内容条上，必须为 0；
        // 高度贴满/超出（含竖图溢出裁切）时可见区=元素框，圆角落在卡片四角，必须给内圆角。
        let (bw, bh) = (274.0, 182.0);
        let inner = crate::palette::inner_border_radius(crate::palette::RADIUS_CARD, 1.0);
        // 3:2：高度 182.7 ≥ 182 → 贴满四角，需要内圆角。
        assert_eq!(preview_image_radius(1500, 1000, bw, bh), inner);
        // 16:9 宽图：内容高 154 < 182 → 上下留边，不给图片圆角。
        assert_eq!(preview_image_radius(1600, 900, bw, bh), 0.0);
        // 3:4 竖图：内容高 365 溢出裁切 → 可见区是整框，需要内圆角。
        assert_eq!(preview_image_radius(900, 1200, bw, bh), inner);
        // 方图：内容高 274 溢出 → 内圆角。
        assert_eq!(preview_image_radius(1000, 1000, bw, bh), inner);
        // 防御：宽高为 0 时按 1 计算，不出现 NaN/除零。
        let r = preview_image_radius(0, 0, bw, bh);
        assert!(r == 0.0 || r == inner, "0 尺寸不应产生非法圆角：{r}");
    }

    #[::core::prelude::v1::test]
    fn multi_action_rows_never_overflow_the_panel() {
        // 面板 308、左右各 16 内边距 → 可用 276。
        let avail = crate::INSPECTOR_W - 32.0;
        assert_eq!(balanced_action_rows(5, avail), vec![3, 2], "收件箱五项分两行");
        assert_eq!(balanced_action_rows(4, avail), vec![2, 2], "归档四项均衡两行");
        assert_eq!(balanced_action_rows(3, avail), vec![3], "全部三项单行");
        assert_eq!(balanced_action_rows(2, avail), vec![2], "回收站两项单行");
        assert_eq!(balanced_action_rows(0, avail), Vec::<usize>::new());
        // 从单个按钮的最小可读宽度起，任意可用宽度下每行都不横向裁切。
        for width in INSP_ACTION_MIN_W.ceil() as usize..=500 {
            let avail = width as f32;
            let rows = balanced_action_rows(5, avail);
            assert_eq!(rows.iter().sum::<usize>(), 5, "按钮不能丢");
            for &n in &rows {
                let need = n as f32 * INSP_ACTION_MIN_W
                    + (n.saturating_sub(1)) as f32 * INSP_ACTION_GAP;
                assert!(need <= avail + 0.01, "avail={avail} row={n} 需要 {need}");
            }
        }
    }

    #[::core::prelude::v1::test]
    fn inspector_preview_is_hidden_only_in_embedded_detail() {
        assert!(
            !show_inspector_preview(Some(crate::PreviewMode::Detail)),
            "详情工作区已有大画布，检查器不再重复预览图"
        );
        assert!(show_inspector_preview(None), "普通选中素材照常展示预览");
        assert!(
            show_inspector_preview(Some(crate::PreviewMode::QuickLook)),
            "空格快看是浮层，检查器预览保持"
        );
    }
}
