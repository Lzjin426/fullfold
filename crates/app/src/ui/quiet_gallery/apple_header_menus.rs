//! iCloud 照片工具栏下拉菜单 / 内容浮层与标题只读胶囊：
//! 浏览方式 / 照片排列 / 缩略图大小 / 媒体筛选 / 日期跳转与范围 / 相簿。

use super::apple_header_layout::TITLE_PILL_W;
use super::*;
use crate::ui::menu::{menu_choice_item, menu_item, menu_item_checked, menu_panel, menu_section};
use crate::ui::metrics::menu as menu_m;
use crate::GRID_PAD_X;

const JUMP_CHIP_H: f32 = 26.0;
const JUMP_GAP: f32 = 4.0;
const MENU_WIDTH: f32 = 264.0;
const DATE_MENU_WIDTH: f32 = 336.0;

fn layout_index(mode: AppleLayoutMode) -> u8 {
    match mode {
        AppleLayoutMode::Justified => 0,
        AppleLayoutMode::Masonry => 1,
        AppleLayoutMode::Square => 2,
    }
}

impl AppView {
    pub(super) fn build_apple_arrange_menu(
        &mut self,
        width: f32,
        max_h: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let mut menu = menu_panel("apple-arrange-menu", width);
        menu.set_max_height(Some(max_h));
        let cur_mode = self.quiet.apple.date_mode;

        menu.block();
        menu.push(menu_section(crate::i18n::t("浏览方式"), &p), menu_m::SECTION_H);
        for m in AppleDateMode::ALL {
            let key = format!("apple:arrange:mode:{}", m.index());
            let hover = self.hover_value(&key);
            let icon = match m {
                AppleDateMode::Year => IconName::Calendar,
                AppleDateMode::Month => IconName::LayoutGrid,
                AppleDateMode::Day => IconName::Rows3,
                AppleDateMode::Continuous => IconName::Images,
            };
            let row = menu_item_checked(&key, icon, m.label(), cur_mode == m, &p, hover, cx)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    if this.quiet.apple.date_mode != m {
                        this.quiet.apple.date_mode = m;
                        if m == AppleDateMode::Year || m == AppleDateMode::Continuous {
                            this.quiet.apple.scope_year = None;
                            this.quiet.apple.scope_month = None;
                        } else if m == AppleDateMode::Month {
                            this.quiet.apple.scope_month = None;
                        }
                    }
                    this.close_apple_menus();
                    this.grid_focus.focus(window, cx);
                    cx.notify();
                }));
            menu.push(row, menu_m::ROW_H);
        }

        if matches!(cur_mode, AppleDateMode::Day | AppleDateMode::Continuous) {
            menu.block();
            menu.push(menu_section(crate::i18n::t("照片排列"), &p), menu_m::SECTION_H);
            let cur_layout = self.quiet.apple.layout_mode;
            for lm in AppleLayoutMode::ALL {
                let key = format!("apple:arrange:layout:{}", layout_index(lm));
                let hover = self.hover_value(&key);
                let icon = match lm {
                    AppleLayoutMode::Justified => IconName::Rows3,
                    AppleLayoutMode::Masonry => IconName::LayoutGrid,
                    AppleLayoutMode::Square => IconName::Images,
                };
                let row = menu_item_checked(&key, icon, lm.label(), cur_layout == lm, &p, hover, cx)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.quiet.apple.layout_mode = lm;
                        this.quiet.apple.aspect_rows = lm != AppleLayoutMode::Square;
                        this.close_apple_menus();
                        this.grid_focus.focus(window, cx);
                        cx.notify();
                    }));
                menu.push(row, menu_m::ROW_H);
            }
        }

        menu.block();
        menu.push(menu_section(crate::i18n::t("缩略图大小"), &p), menu_m::SECTION_H);
        for (delta, key, icon, label) in [
            (28.0, "apple:arrange:zoom-in", IconName::ZoomIn, crate::i18n::t("放大缩略图")),
            (-28.0, "apple:arrange:zoom-out", IconName::ZoomOut, crate::i18n::t("缩小缩略图")),
        ] {
            let hover = self.hover_value(key);
            let row = menu_item(key, icon, label, None, false, &p, hover, cx)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.adjust_tile_scale(delta);
                    cx.notify();
                }));
            menu.push(row, menu_m::ROW_H);
        }
        menu.render(&p)
    }

    pub(super) fn build_apple_filter_menu(
        &mut self,
        width: f32,
        max_h: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let mut menu = menu_panel("apple-filter-menu", width);
        menu.set_max_height(Some(max_h));
        let cur_mf = self.quiet.apple.media_filter;
        let hide_shots = self.quiet.apple.hide_screenshots;
        let recent_only = self.quiet.apple.recently_added_only;
        let imported_only = self.quiet.apple.imported_only;
        let selected_album = self.quiet.apple.selected_album_id.clone();
        let limited = self.quiet.apple.permission.is_limited();

        menu.block();
        menu.push(menu_section(crate::i18n::t("媒体类型"), &p), menu_m::SECTION_H);
        for (ix, mf, icon, label) in [
            (0usize, AppleMediaFilter::All, IconName::Images, crate::i18n::t("全部")),
            (1usize, AppleMediaFilter::Videos, IconName::Video, crate::i18n::t("视频")),
            (2usize, AppleMediaFilter::Screenshots, IconName::Image, crate::i18n::t("截屏")),
        ] {
            let key = format!("apple:filter:media:{ix}");
            let hover = self.hover_value(&key);
            let row = menu_item_checked(&key, icon, label, cur_mf == mf, &p, hover, cx)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.quiet.apple.media_filter = mf;
                    if mf == AppleMediaFilter::Screenshots {
                        this.quiet.apple.hide_screenshots = false;
                    }
                    cx.notify();
                }));
            menu.push(row, menu_m::ROW_H);
        }

        menu.block();
        menu.push(menu_section(crate::i18n::t("筛选"), &p), menu_m::SECTION_H);
        {
            let key = "apple:filter:hide-shots";
            let hover = self.hover_value(key);
            let row = menu_item_checked(
                key,
                IconName::ImageOff,
                crate::i18n::t("隐藏截屏"),
                hide_shots,
                &p,
                hover,
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let next = !hide_shots;
                this.quiet.apple.hide_screenshots = next;
                if next && this.quiet.apple.media_filter == AppleMediaFilter::Screenshots {
                    this.quiet.apple.media_filter = AppleMediaFilter::All;
                }
                cx.notify();
            }));
            menu.push(row, menu_m::ROW_H);
        }
        {
            let key = "apple:filter:recent";
            let hover = self.hover_value(key);
            let row = menu_item_checked(
                key,
                IconName::FileClock,
                crate::i18n::t("最近添加"),
                recent_only,
                &p,
                hover,
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let next = !recent_only;
                this.quiet.apple.recently_added_only = next;
                if next && !this.quiet.apple.albums_loaded {
                    this.request_apple_albums(false);
                }
                cx.notify();
            }));
            menu.push(row, menu_m::ROW_H);
        }
        {
            let key = "apple:filter:imported";
            let hover = self.hover_value(key);
            let row = menu_item_checked(
                key,
                IconName::Inbox,
                crate::i18n::t("已导入"),
                imported_only,
                &p,
                hover,
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let next = !imported_only;
                this.quiet.apple.imported_only = next;
                if next {
                    this.ensure_apple_imported_fresh();
                }
                cx.notify();
            }));
            menu.push(row, menu_m::ROW_H);
        }
        {
            let key = "apple:filter:albums";
            let hover = self.hover_value(key);
            let album_title = selected_album
                .as_deref()
                .and_then(|id| self.quiet.apple.albums.iter().find(|a| a.id == id))
                .map(|a| a.title.clone());
            let label = match album_title {
                Some(title) => format!("{} · {title}", crate::i18n::t("相簿")),
                None => crate::i18n::t("相簿").to_string(),
            };
            let has_album = selected_album.is_some();
            let row = menu_item_checked(&key, IconName::Folders, label, has_album, &p, hover, cx)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.close_apple_menus();
                    this.quiet.apple.album_picker_open = true;
                    this.request_apple_albums(false);
                    cx.notify();
                }));
            menu.push(row, menu_m::ROW_H);
        }

        if self.apple_header_any_filter() {
            menu.block();
            let key = "apple:filter:clear";
            let hover = self.hover_value(key);
            let row = menu_item(
                key,
                IconName::RotateCcw,
                crate::i18n::t("清除筛选"),
                None,
                false,
                &p,
                hover,
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.clear_apple_date_range(Some(window), cx);
                this.close_apple_menus();
                this.grid_focus.focus(window, cx);
                cx.notify();
            }));
            menu.push(row, menu_m::ROW_H);
        }

        if limited {
            menu.block();
            menu.push(
                div()
                    .px(px(menu_m::ROW_PAD_X))
                    .py(px(4.))
                    .text_size(px(11.))
                    .line_height(relative(1.35))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("你目前只允许 Fullfold 访问部分照片")),
                32.0,
            );
            let key = "apple:filter:limited";
            let hover = self.hover_value(key);
            let row = menu_item(
                key,
                IconName::CircleAlert,
                crate::i18n::t("管理可访问照片"),
                None,
                false,
                &p,
                hover,
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_apple_menus();
                this.open_apple_photos_settings(cx);
            }));
            menu.push(row, menu_m::ROW_H);
        }
        menu.render(&p)
    }

    pub(super) fn build_apple_date_menu(
        &mut self,
        width: f32,
        max_h: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let mut menu = menu_panel("apple-date-menu", width);
        menu.set_max_height(Some(max_h));
        let scope_year = self.quiet.apple.scope_year;
        let scope_month = self.quiet.apple.scope_month;
        let date_from = self.quiet.apple.date_from;
        let date_to = self.quiet.apple.date_to;
        let all_active = scope_year.is_none()
            && scope_month.is_none()
            && date_from.is_none()
            && date_to.is_none();

        menu.block();
        menu.push(menu_section(crate::i18n::t("跳转日期"), &p), menu_m::SECTION_H);
        let all_key = "apple:date-menu:all";
        let all_hover = self.hover_value(all_key);
        let all_row = menu_choice_item(all_key, crate::i18n::t("全部日期"), all_active, &p, all_hover, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.clear_apple_date_scope(Some(window), cx);
                this.close_apple_menus();
                this.grid_focus.focus(window, cx);
                cx.notify();
            }));
        menu.push(all_row, menu_m::ROW_H);

        let yms = self.quiet.apple.timeline.year_months();
        if !yms.is_empty() {
            let inner_w = (width - menu_m::PANEL_PAD * 2.0).max(160.0);
            let cols = if inner_w >= 300.0 { 3usize } else { 2usize };
            let cell_w = (((inner_w - 1.0) - JUMP_GAP * (cols as f32 - 1.0)) / cols as f32)
                .floor()
                .max(64.0);
            let shown: Vec<(i32, u32, usize)> = yms.iter().copied().take(24).collect();
            let rows = shown.len().div_ceil(cols);
            let jump_h = rows as f32 * JUMP_CHIP_H + rows.saturating_sub(1) as f32 * JUMP_GAP + 2.0;
            let mut grid = h_flex().w_full().flex_wrap().gap(px(JUMP_GAP));
            for (ix, (y, m, _count)) in shown.into_iter().enumerate() {
                let active = scope_month == Some((y, m))
                    && date_from.is_none()
                    && date_to.is_none();
                grid = grid.child(
                    div()
                        .id(("apple:jump:ym", ix))
                        .w(px(cell_w))
                        .h(px(JUMP_CHIP_H))
                        .px(px(6.))
                        .rounded(px(crate::palette::RADIUS_CHIP))
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .cursor_pointer()
                        .text_size(px(11.5))
                        .font_weight(if active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if active { p.canvas } else { p.text_secondary })
                        .bg(if active { p.text } else { p.subtle })
                        .hover(|h| {
                            if active {
                                h.opacity(0.9)
                            } else {
                                h.bg(p.hover).text_color(p.text)
                            }
                        })
                        .child(
                            div()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(format!("{y}年{m}月")),
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.clear_apple_date_scope(Some(window), cx);
                            this.quiet.apple.date_mode = AppleDateMode::Day;
                            this.quiet.apple.scope_year = Some(y);
                            this.quiet.apple.scope_month = Some((y, m));
                            if let Some(ix) = this.quiet.flat.iter().position(|img| {
                                utc_ymd_from_ms(img.mtime)
                                    .is_some_and(|(yy, mm, _)| yy == y && mm == m)
                            }) {
                                this.apple_timeline_anchor_to(ix, 0.0);
                            }
                            this.close_apple_menus();
                            this.grid_focus.focus(window, cx);
                            cx.notify();
                        })),
                );
            }
            menu.push(grid, jump_h);
        }

        menu.block();
        let has_range = date_from.is_some() || date_to.is_some();
        let has_err = self.quiet.apple.date_range_error.is_some();
        let range_h = if width >= 300.0 { 78.0 } else { 112.0 }
            + if has_range { 6.0 } else { 0.0 }
            + if has_err { 16.0 } else { 0.0 };
        menu.push(self.render_apple_date_range_bar(cx), range_h);
        menu.render(&p)
    }

    pub(super) fn build_apple_album_menu(
        &mut self,
        width: f32,
        max_h: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let mut menu = menu_panel("apple-album-menu", width);
        menu.set_max_height(Some(max_h));
        let selected = self.quiet.apple.selected_album_id.clone();

        menu.block();
        menu.push(menu_section(crate::i18n::t("相簿"), &p), menu_m::SECTION_H);
        let all_key = "apple:album-menu:all";
        let all_hover = self.hover_value(all_key);
        let all_row = menu_item_checked(
            all_key,
            IconName::Folders,
            crate::i18n::t("全部相簿"),
            selected.is_none(),
            &p,
            all_hover,
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.quiet.apple.selected_album_id = None;
            this.close_apple_menus();
            this.grid_focus.focus(window, cx);
            cx.notify();
        }));
        menu.push(all_row, menu_m::ROW_H);

        if self.quiet.apple.albums_loading {
            menu.push(
                div()
                    .px(px(menu_m::ROW_PAD_X))
                    .py(px(6.))
                    .text_size(px(12.))
                    .text_color(p.text_secondary)
                    .child(crate::i18n::t("正在读取相簿…")),
                32.0,
            );
            return menu.render(&p);
        }
        if let Some(err) = self.quiet.apple.albums_error.clone() {
            menu.push(
                div()
                    .px(px(menu_m::ROW_PAD_X))
                    .py(px(6.))
                    .text_size(px(11.5))
                    .line_height(relative(1.35))
                    .text_color(p.danger)
                    .child(err),
                44.0,
            );
            let key = "apple:album:retry";
            let hover = self.hover_value(key);
            let row = menu_item(key, IconName::RefreshCw, crate::i18n::t("重试"), None, false, &p, hover, cx)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.request_apple_albums(true);
                    cx.notify();
                }));
            menu.push(row, menu_m::ROW_H);
            return menu.render(&p);
        }
        if !self.quiet.apple.albums_loaded {
            let key = "apple:album:load";
            let hover = self.hover_value(key);
            let row = menu_item(key, IconName::Folder, crate::i18n::t("加载相簿"), None, false, &p, hover, cx)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.request_apple_albums(true);
                    cx.notify();
                }));
            menu.push(row, menu_m::ROW_H);
            return menu.render(&p);
        }

        let rows = self.quiet.apple_album_rows();
        if rows.is_empty() {
            menu.push(
                div()
                    .px(px(menu_m::ROW_PAD_X))
                    .py(px(6.))
                    .text_size(px(12.))
                    .text_color(p.text_secondary)
                    .child(crate::i18n::t("当前授权范围内没有相簿")),
                32.0,
            );
            return menu.render(&p);
        }
        for (ix, row) in rows.iter().enumerate() {
            let aid = row.id.clone();
            let title = row.title.clone();
            let count = row.count;
            let key = format!("apple:album-menu:item:{ix}");
            let hover = self.hover_value(&key);
            let active = selected.as_deref() == Some(aid.as_str());
            let row = menu_item_checked(
                &key,
                IconName::Folder,
                format!("{title} ({count})"),
                active,
                &p,
                hover,
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.quiet.apple.selected_album_id = Some(aid.clone());
                this.quiet.apple.imported_only = false;
                this.quiet.apple.recently_added_only = false;
                this.close_apple_menus();
                this.grid_focus.focus(window, cx);
                cx.notify();
            }));
            menu.push(row, menu_m::ROW_H);
        }
        menu.render(&p)
    }

    /// 当前打开的下拉菜单浮层（覆盖内容区，点击外部 / Esc 关闭）。
    pub(super) fn render_apple_menu_overlay(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let any_open = self.quiet.apple.arrange_menu_open
            || self.quiet.apple.filter_menu_open
            || self.quiet.apple.date_jump_open
            || self.quiet.apple.album_picker_open;
        if !any_open {
            return None;
        }
        let content_w = self.collection.content_w.max(1.0);
        let header_h = self.apple_header_height();
        let max_h = (self.viewport_h - header_h - 72.0).clamp(180.0, 480.0);
        let width = (content_w - 24.0).clamp(200.0, MENU_WIDTH);
        let date_width = (content_w - 24.0).clamp(220.0, DATE_MENU_WIDTH);
        let panel = if self.quiet.apple.album_picker_open {
            self.build_apple_album_menu(width, max_h, cx)
        } else if self.quiet.apple.date_jump_open {
            self.build_apple_date_menu(date_width, max_h, cx)
        } else if self.quiet.apple.filter_menu_open {
            self.build_apple_filter_menu(width, max_h, cx)
        } else {
            self.build_apple_arrange_menu(width, max_h, cx)
        };
        Some(
            div()
                .absolute()
                .top(px(header_h))
                .left_0()
                .right_0()
                .bottom_0()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.close_apple_menus();
                        this.grid_focus.focus(window, cx);
                        cx.notify();
                    }),
                )
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(div().absolute().top(px(4.)).right(px(GRID_PAD_X)).child(panel)),
        )
    }

    /// 顶栏「iCloud 照片 · 数量 [只读]」胶囊：普通 flex 流内可截断元素，绝不定位于覆盖层。
    pub(super) fn apple_title_pill(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let key = "apple:title-pill";
        let hover = self.hover_value(key);
        let total = if self.apple_display_unverified() {
            "—".to_string()
        } else {
            self.quiet
                .phase
                .total()
                .map(crate::fake::fmt_num)
                .unwrap_or_else(|| "—".to_string())
        };
        let title = self
            .active_quiet_repo()
            .map(crate::ui::quiet_gallery_view::quiet_repo_display_name)
            .unwrap_or_else(|| crate::i18n::t("iCloud 照片").to_string());
        let icon = crate::ui::quiet_gallery_view::external_repo_icon(
            fullfold_core::config::settings::ExternalRepoKind::ApplePhotos,
            15.,
            p.text_secondary,
            1.0,
            p.is_dark,
        );
        div()
            .id(key)
            .h(px(metrics::CONTROL_TALL))
            .px(px(metrics::SPACE_6))
            .max_w(px(TITLE_PILL_W))
            .flex_shrink_0()
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .bg(crate::palette::alpha_mul(p.hover, hover))
            .flex()
            .items_center()
            .gap(px(metrics::SPACE_6))
            .cursor_pointer()
            .child(div().flex_shrink_0().child(icon))
            .child(
                div()
                    .min_w(px(0.))
                    .flex_shrink(1.0)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(metrics::TEXT_TITLE_M))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(relative(metrics::LH_TITLE))
                    .text_color(p.text)
                    .child(title),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_tertiary)
                    .child(format!("· {total}")),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(6.))
                    .h(px(18.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(p.subtle)
                    .border_1()
                    .border_color(p.divider)
                    .flex()
                    .items_center()
                    .text_size(px(10.5))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("只读")),
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("apple:title-pill", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_apple_menus();
                this.quiet.pending_scroll_y = Some(0.0);
                this.quiet.apple.timeline.set_anchor(None);
                this.quiet.apple.timeline.request_scroll_target(None);
                cx.notify();
            }))
    }
}
