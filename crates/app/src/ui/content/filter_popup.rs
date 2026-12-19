//! 顶栏「筛选与排序」浮层（`PopupKind::Filter`）的排序与整理区块。
//!
//! 主色色带与二维调色板在 `filter_color.rs`；本文件负责：
//! 凹槽分段排序、整理状态轻开关、类型 / 标签零描边小按钮、格式 4 × 2 栅格。

use super::*;
use crate::palette::{alpha_mul, mix, Palette, RADIUS_CHIP, RADIUS_CONTROL, RADIUS_TROUGH};
use crate::ui::widgets::{seg_label_tint, seg_slide_thumb, seg_trough_shell};
use gpui_kit::component::scroll::ScrollableElement;

/// 图库与剪藏共用的紧凑面板宽度（264–272 区间）。
pub(crate) const FILTER_PANEL_W: f32 = 268.0;

const SEC_HEAD_H: f32 = menu_metrics::SECTION_H;
const SEC_HEAD_GAP: f32 = metrics::SPACE_4;
pub(super) const SEC_HEAD_TOTAL: f32 = SEC_HEAD_H + SEC_HEAD_GAP;
const SORT_ROW_H: f32 = 28.0;
const STATE_ROW_H: f32 = 28.0;
const EXT_CELL_H: f32 = 25.0;
const EXT_GAP: f32 = 3.0;
pub(super) const TAG_MAX_H: f32 = 82.0;

// ---------- 排序维度 / 方向映射 ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SortAxis {
    Time,
    Title,
    Size,
}

pub(crate) fn sort_axis(sort: Sort) -> SortAxis {
    match sort {
        Sort::AddedDesc | Sort::AddedAsc => SortAxis::Time,
        Sort::TitleAsc | Sort::TitleDesc => SortAxis::Title,
        Sort::SizeDesc | Sort::SizeAsc => SortAxis::Size,
    }
}

pub(crate) fn sort_is_desc(sort: Sort) -> bool {
    matches!(sort, Sort::AddedDesc | Sort::TitleDesc | Sort::SizeDesc)
}

pub(crate) fn sort_with(axis: SortAxis, desc: bool) -> Sort {
    match (axis, desc) {
        (SortAxis::Time, true) => Sort::AddedDesc,
        (SortAxis::Time, false) => Sort::AddedAsc,
        (SortAxis::Title, true) => Sort::TitleDesc,
        (SortAxis::Title, false) => Sort::TitleAsc,
        (SortAxis::Size, true) => Sort::SizeDesc,
        (SortAxis::Size, false) => Sort::SizeAsc,
    }
}

/// 方向按钮的自然语义文案（时间 / 标题 / 大小三套方言）。
pub(crate) fn sort_dir_label(axis: SortAxis, desc: bool) -> &'static str {
    match (axis, desc) {
        (SortAxis::Time, true) => crate::i18n::t("新→旧"),
        (SortAxis::Time, false) => crate::i18n::t("旧→新"),
        (SortAxis::Title, true) => "Z→A",
        (SortAxis::Title, false) => "A→Z",
        (SortAxis::Size, true) => crate::i18n::t("大→小"),
        (SortAxis::Size, false) => crate::i18n::t("小→大"),
    }
}

/// 剪藏空间没有「大小」分段，旧偏好残留时显示为时间维度。
pub(crate) fn display_sort_axis(sort: Sort, is_gallery: bool) -> SortAxis {
    match sort_axis(sort) {
        SortAxis::Size if !is_gallery => SortAxis::Time,
        axis => axis,
    }
}

/// 打开浮层只读排序：返回 `(展示维度, 是否倒序)`，绝不修改持久化偏好。
/// 剪藏空间没有「大小」分段时展示层回落时间维度，但 `navigation.sort` 原样保留。
pub(crate) fn popup_sort_view(sort: Sort, is_gallery: bool) -> (SortAxis, bool) {
    (display_sort_axis(sort, is_gallery), sort_is_desc(sort))
}

/// 排序维度在分段槽中的归一化相位（0..=1，供共享滑块 `SegSlide` 定位）。
pub(crate) fn sort_axis_phase(sort: Sort, is_gallery: bool) -> f32 {
    let axis = display_sort_axis(sort, is_gallery);
    let segments = if is_gallery { 3 } else { 2 };
    let index = match axis {
        SortAxis::Time => 0,
        SortAxis::Title => 1,
        SortAxis::Size => 2,
    }
    .min(segments - 1);
    index as f32 / (segments - 1) as f32
}

// ---------- 区块标题与轻量小控件 ----------

pub(crate) fn section_label(label: impl Into<String>, p: &Palette) -> Div {
    div()
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text_secondary)
        .child(label.into())
}

pub(crate) fn section_head(label: impl Into<String>, p: &Palette) -> Div {
    h_flex()
        .flex_shrink_0()
        .h(px(SEC_HEAD_H))
        .mb(px(SEC_HEAD_GAP))
        .px(px(metrics::SPACE_2))
        .items_center()
        .justify_between()
        .child(section_label(label, p))
}

pub(crate) fn section_head_with(
    label: impl Into<String>,
    right: impl IntoElement,
    p: &Palette,
) -> Div {
    section_head(label, p).child(right)
}

/// 无硬边框轻开关：未选极淡底，悬停柔和变深，选中亮 accent_soft + 蓝字 + 细勾。
fn ghost_toggle(
    key: &str,
    label: &str,
    selected: bool,
    hover: f32,
    p: &Palette,
    cx: &mut Context<AppView>,
    on_click: impl Fn(&mut AppView, &mut Context<AppView>) + 'static,
) -> Stateful<Div> {
    let key_s = key.to_string();
    h_flex()
        .id(key_s.clone())
        .flex_1()
        .h(px(STATE_ROW_H))
        .px(px(metrics::SPACE_8))
        .rounded(px(7.))
        .justify_between()
        .items_center()
        .flex_shrink_0()
        .cursor_pointer()
        .bg(if selected {
            p.active
        } else {
            alpha_mul(p.hover, hover)
        })
        .text_size(px(metrics::TEXT_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if selected {
            p.text
        } else {
            mix(p.text_secondary, p.text, hover)
        })
        .child(label.to_string())
        .when(selected, |d| {
            d.child(icon_el(IconName::Check, metrics::ICON_INLINE, p.text_secondary))
        })
        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_hover_target(&key_s, if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            on_click(this, cx);
            this.hist_push();
            cx.notify();
        }))
}

/// 标签 / 类型用的零描边小按钮：透明底 + 悬停轻灰，选中亮系统蓝。
pub(super) fn soft_chip(key: &str, label: &str, selected: bool, hover: f32, p: &Palette) -> Stateful<Div> {
    div()
        .id(key.to_string())
        .h(px(24.))
        .px(px(7.))
        .flex_shrink_0()
        .rounded(px(RADIUS_CHIP))
        .flex()
        .items_center()
        .cursor_pointer()
        .bg(if selected {
            p.active
        } else {
            alpha_mul(p.hover, hover)
        })
        .text_size(px(11.5))
        .font_weight(if selected {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        })
        .text_color(if selected {
            p.text
        } else {
            mix(p.text_secondary, p.text, hover)
        })
        .child(label.to_string())
}

// ---------- 浮层主体 ----------

impl AppView {
    pub(crate) fn fill_filter_popup(
        &mut self,
        menu: &mut crate::ui::menu::MenuPanel,
        _window: &mut Window,
        cx: &mut Context<Self>,
        is_gallery: bool,
    ) {
        let p = self.palette;
        let avail_w = (FILTER_PANEL_W - menu_metrics::PANEL_PAD * 2.0 - metrics::SPACE_8).max(80.0);

        // 外部 Folder 只读视图：复用同一筛选入口，仅提供跨文件夹标签筛选；主图库行为不变。
        if self.quiet_gallery_active()
            && self
                .active_quiet_repo()
                .is_some_and(|repo| repo.kind == fullfold_core::config::settings::ExternalRepoKind::Folder)
        {
            self.fill_quiet_folder_filter_popup(menu, _window, cx);
            return;
        }
        // Eagle 只读视图：同一筛选入口展示内存目录的可见文件夹层次（不建第二套组件）。
        if self.quiet_gallery_active()
            && self
                .active_quiet_repo()
                .is_some_and(|repo| repo.kind == fullfold_core::config::settings::ExternalRepoKind::Eagle)
        {
            self.fill_quiet_eagle_filter_popup(menu, _window, cx);
            return;
        }
        self.push_sort_block(menu, &p, cx, is_gallery);
        self.push_state_block(menu, &p, cx);
        self.push_rating_block(menu, &p, cx);
        if self.space == AppSpace::Gallery && !self.quiet_gallery_active() {
            self.push_source_block(menu, &p, cx, avail_w);
        }
        self.push_kind_block(menu, &p, cx, avail_w);
        self.push_tag_block(menu, &p, cx, avail_w);
        if is_gallery {
            self.push_orientation_block(menu, &p, cx);
            self.push_filter_color_block(menu, &p, cx);
            self.push_ext_block(menu, &p, cx);
        }
    }
    fn push_orientation_block(&mut self, menu: &mut crate::ui::menu::MenuPanel, p: &Palette, cx: &mut Context<Self>) {
        menu.block();
        menu.push(section_head(crate::i18n::t("方向"), p), SEC_HEAD_TOTAL);
        let cur = self.navigation.conds.orientation;
        let mut row = h_flex().w_full().gap(px(4.));
        for (id, val, label) in [
            ("pop:ori:land", crate::api::OrientationFilter::Landscape, crate::i18n::t("横图")),
            ("pop:ori:port", crate::api::OrientationFilter::Portrait, crate::i18n::t("竖图")),
        ] {
            let active = cur == Some(val);
            let h = self.hover_value(id);
            let (bg, fg, weight) = if active { (p.accent_soft, p.accent, FontWeight::MEDIUM) } else { (alpha_mul(p.hover, h), p.text_secondary, FontWeight::NORMAL) };
            row = row.child(
                div().id(id).flex_1().h(px(EXT_CELL_H)).rounded(px(RADIUS_CHIP))
                    .flex().items_center().justify_center().cursor_pointer().text_size(px(11.5))
                    .bg(bg).text_color(fg).font_weight(weight)
                    .on_hover(cx.listener(move |this, v: &bool, _, cx| { this.set_hover_target(id, if *v { 1. } else { 0. }); cx.notify(); }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.navigation.conds.orientation = if active { None } else { Some(val) };
                        this.request_query(true); this.hist_push(); cx.notify();
                    }))
                    .child(label),
            );
        }
        menu.push(row, EXT_CELL_H + metrics::SPACE_4);
    }

    // ---- 排序 ----

    fn push_sort_block(
        &mut self,
        menu: &mut crate::ui::menu::MenuPanel,
        p: &Palette,
        cx: &mut Context<Self>,
        is_gallery: bool,
    ) {
        menu.block();
        let mut head = section_head(crate::i18n::t("排序"), p);
        if !self.navigation.conds.is_empty() {
            let key = "pop:clear-filters";
            let hover = self.hover_value(key);
            head = head.child(
                div()
                    .id(key)
                    .h(px(18.))
                    .px(px(5.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .bg(alpha_mul(p.hover, 0.55 + 0.45 * hover))
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(mix(p.text_secondary, p.text, hover))
                    .child(crate::i18n::t("清空筛选"))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.navigation.conds.clear();
                        this.navigation.filter_picker.reset();
                        this.request_query(true);
                        this.hist_push();
                        cx.notify();
                    })),
            );
        }
        menu.push(head, SEC_HEAD_TOTAL);

        let axes: &[(SortAxis, &str)] = if is_gallery {
            &[
                (SortAxis::Time, crate::i18n::t("时间")),
                (SortAxis::Title, crate::i18n::t("标题")),
                (SortAxis::Size, crate::i18n::t("大小")),
            ]
        } else {
            &[(SortAxis::Time, crate::i18n::t("时间")), (SortAxis::Title, crate::i18n::t("标题"))]
        };
        let (current, desc) = popup_sort_view(self.navigation.sort, is_gallery);

        // 与侧栏「剪藏 | 图像」/阅读分段共用同一套凹槽瓷片滑块与 220ms 平移。
        let slide = self
            .presentation
            .filter_sort_slide
            .value(Instant::now())
            .clamp(0.0, 1.0);
        let mut trough = seg_trough_shell(p)
            .flex_1()
            .h(px(SORT_ROW_H))
            .flex_shrink_0();
        for (ix, &(axis, label)) in axes.iter().enumerate() {
            let active = current == axis;
            let key = format!("pop:sort:{label}");
            let hover = self.hover_value(&key);
            let inactive = mix(p.text_secondary, p.text, hover);
            let seg = div()
                .id(key.clone())
                .relative()
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(crate::palette::concentric_radius(RADIUS_TROUGH, 2.0)))
                .cursor_pointer()
                .text_size(px(metrics::TEXT_CAPTION))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(seg_label_tint(p.text, inactive, ix, slide, axes.len()))
                .when(ix == 0, |d| {
                    d.child(seg_slide_thumb(
                        p,
                        slide,
                        axes.len(),
                        2.0,
                        RADIUS_TROUGH,
                    ))
                })
                .child(label.to_string())
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let actual = display_sort_axis(this.navigation.sort, is_gallery);
                    let next_desc = if actual == axis {
                        !sort_is_desc(this.navigation.sort)
                    } else {
                        axis != SortAxis::Title
                    };
                    this.apply_filter_sort(sort_with(axis, next_desc), cx);
                }));
            trough = trough.child(seg);
        }

        let dir_label = sort_dir_label(current, desc);
        let dir_key = "pop:sort:dir";
        let dir_hover = self.hover_value(dir_key);
        let dir = h_flex()
            .id(dir_key)
            .h(px(SORT_ROW_H))
            .px(px(7.))
            .gap(px(3.))
            .flex_shrink_0()
            .items_center()
            .rounded(px(RADIUS_CONTROL))
            .cursor_pointer()
            .bg(alpha_mul(p.hover, dir_hover))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(mix(p.text_secondary, p.text, dir_hover))
            .child(icon_el(
                if desc {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronUp
                },
                11.,
                mix(p.text_tertiary, p.text, dir_hover),
            ))
            .child(dir_label)
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(dir_key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let axis = display_sort_axis(this.navigation.sort, is_gallery);
                let next = sort_with(axis, !sort_is_desc(this.navigation.sort));
                this.apply_filter_sort(next, cx);
            }));

        menu.push(
            h_flex()
                .gap(px(5.))
                .items_center()
                .flex_shrink_0()
                .child(trough)
                .child(dir),
            SORT_ROW_H,
        );
    }

    fn apply_filter_sort(&mut self, sort: Sort, cx: &mut Context<Self>) {
        if self.navigation.sort == sort {
            return;
        }
        self.navigation.sort = sort;
        let phase = sort_axis_phase(sort, self.space == AppSpace::Gallery);
        self.presentation
            .filter_sort_slide
            .set(phase, (cx.reduce_motion() || !crate::motion::ui_motion_enabled()), Instant::now());
        // 排序是独立偏好：只改排序也要立刻落盘。
        self.save_preferences();
        self.request_query(true);
        self.hist_push();
        self.restart_view_fade();
        cx.notify();
    }

    // ---- 整理状态 ----

    fn push_state_block(
        &mut self,
        menu: &mut crate::ui::menu::MenuPanel,
        p: &Palette,
        cx: &mut Context<Self>,
    ) {
        menu.block();
        menu.push(section_head(crate::i18n::t("整理状态"), p), SEC_HEAD_TOTAL);
        let mut row = h_flex().gap(px(metrics::SPACE_4)).flex_shrink_0();
        for (suffix, label, selected, is_untagged) in [
            (
                "uncategorized",
                crate::i18n::t("未分类"),
                self.navigation.conds.uncategorized,
                false,
            ),
            ("untagged", crate::i18n::t("未标签"), self.navigation.conds.untagged, true),
        ] {
            let key = format!("pop:state:{suffix}");
            let hover = self.hover_value(&key);
            row = row.child(ghost_toggle(
                &key,
                label,
                selected,
                hover,
                p,
                cx,
                move |this, _cx| {
                    if is_untagged {
                        this.navigation.conds.untagged = !this.navigation.conds.untagged;
                    } else {
                        this.navigation.conds.uncategorized = !this.navigation.conds.uncategorized;
                    }
                    this.request_query(true);
                },
            ));
        }
        menu.push(row, STATE_ROW_H);
    }

    // ---- 来源（四来源统一展示时按来源过滤） ----

    fn push_source_block(
        &mut self,
        menu: &mut crate::ui::menu::MenuPanel,
        p: &Palette,
        cx: &mut Context<Self>,
        avail_w: f32,
    ) {
        menu.block();
        menu.push(section_head(crate::i18n::t("来源"), p), SEC_HEAD_TOTAL);
        let mut row = h_flex()
            .px(px(metrics::SPACE_4))
            .gap(px(metrics::SPACE_4))
            .flex_wrap()
            .flex_shrink_0();
        let mut widths = Vec::new();
        for source in [
            crate::api::ItemSourceKind::Internal,
            crate::api::ItemSourceKind::Folder,
            crate::api::ItemSourceKind::Quiet,
            crate::api::ItemSourceKind::Obsidian,
            crate::api::ItemSourceKind::Eagle,
        ] {
            let label = crate::state::external_search::source_label(source);
            let selected = self.navigation.conds.has_source(source);
            let key = format!("pop:source:{}", source.as_str());
            let hover = self.hover_value(&key);
            widths.push(est_text_width(&label, 11.5) + metrics::SPACE_20);
            row = row.child(
                soft_chip(&key, &label, selected, hover, p)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.navigation.conds.toggle_source(source);
                        this.request_query(true);
                        this.hist_push();
                        cx.notify();
                    })),
            );
        }
        let h = wrapped_height(widths, avail_w, 24.0, metrics::SPACE_4, metrics::SPACE_4);
        menu.push(row, h);
    }

    // ---- 类型 ----

    fn push_kind_block(
        &mut self,
        menu: &mut crate::ui::menu::MenuPanel,
        p: &Palette,
        cx: &mut Context<Self>,
        avail_w: f32,
    ) {
        let mut kinds: Vec<ItemKind> = self.navigation.conds.kinds.clone();
        for item in self.collection.items.iter() {
            if !kinds.contains(&item.kind) {
                kinds.push(item.kind);
            }
        }
        if kinds.len() < 2 && self.navigation.conds.kinds.is_empty() {
            return;
        }
        menu.block();
        menu.push(section_head(crate::i18n::t("类型"), p), SEC_HEAD_TOTAL);
        let mut row = h_flex()
            .px(px(metrics::SPACE_4))
            .gap(px(metrics::SPACE_4))
            .flex_wrap()
            .flex_shrink_0();
        let mut widths = Vec::new();
        for (kind, label) in [
            (ItemKind::Image, crate::i18n::t("图像")),
            (ItemKind::Article, crate::i18n::t("剪藏")),
            (ItemKind::Video, crate::i18n::t("视频")),
        ] {
            let selected = self.navigation.conds.kinds.contains(&kind);
            let key = format!("pop:kind:{label}");
            let hover = self.hover_value(&key);
            widths.push(est_text_width(label, 11.5) + metrics::SPACE_20);
            row = row.child(
                soft_chip(&key, label, selected, hover, p)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.navigation.conds.toggle_kind(kind);
                        this.request_query(true);
                        this.hist_push();
                        cx.notify();
                    })),
            );
        }
        let h = wrapped_height(widths, avail_w, 24.0, metrics::SPACE_4, metrics::SPACE_4);
        menu.push(row, h);
    }

    // ---- 标签 ----

    fn push_tag_block(
        &mut self,
        menu: &mut crate::ui::menu::MenuPanel,
        p: &Palette,
        cx: &mut Context<Self>,
        avail_w: f32,
    ) {
        if self.collection.tags.is_empty() {
            return;
        }
        menu.block();
        let selected_n = self.navigation.conds.tags.len();
        menu.push(
            section_head_with(
                crate::i18n::t("标签"),
                div()
                    .text_size(px(11.))
                    .text_color(p.text_tertiary)
                    .child(if selected_n > 0 {
                        crate::i18n::tf("已选 {selected_n}", &[("selected_n", format!("{}", selected_n))])
                    } else {
                        String::new()
                    }),
                p,
            ),
            SEC_HEAD_TOTAL,
        );
        let mut wrap = h_flex()
            .w_full()
            .px(px(metrics::SPACE_4))
            .gap(px(metrics::SPACE_4))
            .flex_wrap()
            .flex_shrink_0();
        let mut widths = Vec::new();
        for tc in self.collection.tags.iter().take(24) {
            let name = tc.name.clone();
            let selected = self.navigation.conds.has_tag(&name);
            let key = format!("pop:tag:{name}");
            let hover = self.hover_value(&key);
            widths.push(est_text_width(&format!("#{name}"), 11.5) + metrics::SPACE_20);
            wrap = wrap.child(
                soft_chip(&key, &format!("#{name}"), selected, hover, p)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.navigation.conds.toggle_tag(&name);
                        this.request_query(true);
                        this.hist_push();
                        cx.notify();
                    })),
            );
        }
        let natural = wrapped_height(widths, avail_w, 24.0, metrics::SPACE_4, metrics::SPACE_4);
        let h = natural.min(TAG_MAX_H);
        let wrap: AnyElement = if natural > TAG_MAX_H + 0.5 {
            wrap.max_h(px(TAG_MAX_H))
                .overflow_y_scrollbar()
                .id("pop:tags-scroll")
                .into_any_element()
        } else {
            wrap.into_any_element()
        };
        menu.push(wrap, h);
    }

    // ---- 格式 ----

    fn push_ext_block(
        &mut self,
        menu: &mut crate::ui::menu::MenuPanel,
        p: &Palette,
        cx: &mut Context<Self>,
    ) {
        menu.block();
        let selected_n = self.navigation.conds.exts.len();
        menu.push(
            section_head_with(
                crate::i18n::t("格式"),
                div()
                    .text_size(px(11.))
                    .text_color(p.text_tertiary)
                    .child(if selected_n > 0 {
                        crate::i18n::tf("已选 {selected_n}", &[("selected_n", format!("{}", selected_n))])
                    } else {
                        String::new()
                    }),
                p,
            ),
            SEC_HEAD_TOTAL,
        );

        let mut grid = v_flex()
            .px(px(metrics::SPACE_4))
            .gap(px(EXT_GAP))
            .flex_shrink_0();
        for chunk in POPUP_EXTS.chunks(4) {
            let mut row = h_flex().gap(px(EXT_GAP)).h(px(EXT_CELL_H)).flex_shrink_0();
            for ext in chunk {
                let selected = self.navigation.conds.exts.iter().any(|e| e == ext);
                let key = format!("pop:ext:{ext}");
                let hover = self.hover_value(&key);
                let label = ext.to_uppercase();
                let ext = ext.to_string();
                row = row.child(
                    div()
                        .id(key.clone())
                        .flex_1()
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(RADIUS_CHIP))
                        .cursor_pointer()
                        .bg(if selected {
                            p.active
                        } else {
                            alpha_mul(p.hover, hover)
                        })
                        .text_size(px(11.))
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if selected {
                            p.text
                        } else {
                            mix(p.text_secondary, p.text, hover)
                        })
                        .child(label)
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigation.conds.toggle_ext(&ext);
                            this.request_query(true);
                            this.hist_push();
                            cx.notify();
                        })),
                );
            }
            grid = grid.child(row);
        }
        menu.push(grid, EXT_CELL_H * 2.0 + EXT_GAP);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn sort_axis_and_direction_mapping_round_trips() {
        for (axis, desc) in [
            (SortAxis::Time, true),
            (SortAxis::Time, false),
            (SortAxis::Title, true),
            (SortAxis::Title, false),
            (SortAxis::Size, true),
            (SortAxis::Size, false),
        ] {
            let sort = sort_with(axis, desc);
            assert_eq!(sort_axis(sort), axis);
            assert_eq!(sort_is_desc(sort), desc);
        }
    }

    #[::core::prelude::v1::test]
    fn direction_labels_use_natural_language_per_axis() {
        assert_eq!(sort_dir_label(SortAxis::Time, true), "新→旧");
        assert_eq!(sort_dir_label(SortAxis::Time, false), "旧→新");
        assert_eq!(sort_dir_label(SortAxis::Title, true), "Z→A");
        assert_eq!(sort_dir_label(SortAxis::Title, false), "A→Z");
        assert_eq!(sort_dir_label(SortAxis::Size, true), "大→小");
        assert_eq!(sort_dir_label(SortAxis::Size, false), "小→大");
    }

    #[::core::prelude::v1::test]
    fn clips_display_falls_back_to_time_when_size_was_saved() {
        assert_eq!(display_sort_axis(Sort::SizeDesc, false), SortAxis::Time);
        assert_eq!(display_sort_axis(Sort::SizeDesc, true), SortAxis::Size);
        assert_eq!(display_sort_axis(Sort::TitleAsc, false), SortAxis::Title);
    }

    #[::core::prelude::v1::test]
    fn clips_popup_display_never_rewrites_saved_size_sort() {
        // 打开浮层只影响展示维度；图库保存的 Size* 偏好必须原样保留，
        // 只有用户真正点选排序时才会 save_preferences。
        let saved = Sort::SizeDesc;
        let (axis, desc) = popup_sort_view(saved, false);
        assert_eq!(axis, SortAxis::Time, "剪藏展示回落时间维度");
        assert!(desc);
        assert_eq!(sort_axis(saved), SortAxis::Size, "持久化排序偏好未被改写");
    }

    #[::core::prelude::v1::test]
    fn layout_heights_match_the_compact_spec() {
        assert_eq!(SEC_HEAD_TOTAL, 24.0);
        assert_eq!(SORT_ROW_H, 28.0);
        assert_eq!(STATE_ROW_H, 28.0);
        assert_eq!(EXT_CELL_H * 2.0 + EXT_GAP, 53.0);
        assert_eq!(TAG_MAX_H, 82.0);
        assert_eq!(FILTER_PANEL_W, 268.0);
    }
}
