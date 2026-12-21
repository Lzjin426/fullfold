//! iCloud 照片起止日期范围解析、校验与筛选条 UI（复用共享 `Input` 原语）。

use gpui_kit::component::input::{Input, InputState};

use super::*;

fn is_leap_year(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(y) => 29,
        2 => 28,
        _ => 0,
    }
}

/// 解析 `YYYY-MM-DD`（兼容 `YYYY/MM/DD`）；空串返回 `Ok(None)`。
pub(crate) fn parse_ymd(raw: &str) -> Result<Option<(i32, u32, u32)>, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let normalized = trimmed.replace('/', "-");
    let mut parts = normalized.split('-');
    let (Some(ys), Some(ms), Some(ds), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err("日期格式请用 YYYY-MM-DD");
    };
    if ys.len() != 4 || ms.is_empty() || ms.len() > 2 || ds.is_empty() || ds.len() > 2 {
        return Err("日期格式请用 YYYY-MM-DD");
    }
    let (Ok(y), Ok(m), Ok(d)) = (ys.parse::<i32>(), ms.parse::<u32>(), ds.parse::<u32>()) else {
        return Err("日期格式请用 YYYY-MM-DD");
    };
    if !(1900..=2999).contains(&y) || m == 0 || m > 12 || d == 0 || d > days_in_month(y, m) {
        return Err("日期格式请用 YYYY-MM-DD");
    }
    Ok(Some((y, m, d)))
}

/// 校验起止日期：两者皆非空时结束日期必须晚于或等于开始日期。
pub(crate) fn validate_date_range(
    from: Option<(i32, u32, u32)>,
    to: Option<(i32, u32, u32)>,
) -> Result<(), &'static str> {
    if let (Some(f), Some(t)) = (from, to) {
        if f > t {
            return Err("结束日期应晚于或等于开始日期");
        }
    }
    Ok(())
}

pub(crate) fn format_ymd((y, m, d): (i32, u32, u32)) -> String {
    format!("{y:04}-{m:02}-{d:02}")
}

/// 格式化已生效的起止日期筛选标签；均未设置时返回 `None`。
pub(crate) fn format_active_date_range(
    from: Option<(i32, u32, u32)>,
    to: Option<(i32, u32, u32)>,
) -> Option<String> {
    match (from, to) {
        (Some(f), Some(t)) if f == t => Some(format_ymd(f)),
        (Some(f), Some(t)) => Some(format!("{} – {}", format_ymd(f), format_ymd(t))),
        (Some(f), None) => Some(crate::i18n::tf("{d} 起", &[("d", format_ymd(f))])),
        (None, Some(t)) => Some(crate::i18n::tf("至 {d}", &[("d", format_ymd(t))])),
        (None, None) => None,
    }
}

impl AppView {
    pub(crate) fn ensure_apple_date_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from_val = self.quiet.apple.date_from.map(format_ymd).unwrap_or_default();
        let to_val = self.quiet.apple.date_to.map(format_ymd).unwrap_or_default();
        if let Some(ent) = &self.quiet.apple.date_from_input {
            ent.update(cx, |st, cx| st.set_value(from_val, window, cx));
        } else {
            let ent = cx.new(|cx| {
                let mut st = InputState::new(window, cx).placeholder("YYYY-MM-DD");
                st.set_value(from_val, window, cx);
                st
            });
            self.quiet.apple.date_from_input = Some(ent);
        }
        if let Some(ent) = &self.quiet.apple.date_to_input {
            ent.update(cx, |st, cx| st.set_value(to_val, window, cx));
        } else {
            let ent = cx.new(|cx| {
                let mut st = InputState::new(window, cx).placeholder("YYYY-MM-DD");
                st.set_value(to_val, window, cx);
                st
            });
            self.quiet.apple.date_to_input = Some(ent);
        }
    }

    /// 只清除日期范围 / 钻取年份月份（保留媒体类型、相簿、已导入等其它筛选）。
    pub(crate) fn clear_apple_date_scope(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.quiet.apple.date_from = None;
        self.quiet.apple.date_to = None;
        self.quiet.apple.date_range_error = None;
        self.quiet.apple.scope_year = None;
        self.quiet.apple.scope_month = None;
        if let Some(w) = window {
            if let Some(ent) = self.quiet.apple.date_from_input.clone() {
                ent.update(cx, |st, cx| st.set_value("", w, cx));
            }
            if let Some(ent) = self.quiet.apple.date_to_input.clone() {
                ent.update(cx, |st, cx| st.set_value("", w, cx));
            }
        }
    }

    pub(crate) fn clear_apple_date_range(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.quiet.apple.date_from = None;
        self.quiet.apple.date_to = None;
        self.quiet.apple.date_range_error = None;
        self.quiet.apple.media_filter = AppleMediaFilter::All;
        self.quiet.apple.hide_screenshots = false;
        self.quiet.apple.recently_added_only = false;
        self.quiet.apple.imported_only = false;
        self.quiet.apple.selected_album_id = None;
        self.quiet.apple.album_picker_open = false;
        self.quiet.apple.scope_year = None;
        self.quiet.apple.scope_month = None;
        self.quiet.apple.timeline_limit = APPLE_TIMELINE_PAGE_SIZE;
        if let Some(w) = window {
            if let Some(ent) = self.quiet.apple.date_from_input.clone() {
                ent.update(cx, |st, cx| st.set_value("", w, cx));
            }
            if let Some(ent) = self.quiet.apple.date_to_input.clone() {
                ent.update(cx, |st, cx| st.set_value("", w, cx));
            }
            self.grid_focus.focus(w, cx);
        }
    }

    pub(super) fn apply_apple_date_range(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw_from = self.quiet.apple.date_from_input.as_ref().map(|e| e.read(cx).value().to_string()).unwrap_or_default();
        let raw_to = self.quiet.apple.date_to_input.as_ref().map(|e| e.read(cx).value().to_string()).unwrap_or_default();
        let from = match parse_ymd(&raw_from) {
            Ok(v) => v,
            Err(msg) => { self.quiet.apple.date_range_error = Some(crate::i18n::t(msg).to_string()); cx.notify(); return; }
        };
        let to = match parse_ymd(&raw_to) {
            Ok(v) => v,
            Err(msg) => { self.quiet.apple.date_range_error = Some(crate::i18n::t(msg).to_string()); cx.notify(); return; }
        };
        if let Err(msg) = validate_date_range(from, to) {
            self.quiet.apple.date_range_error = Some(crate::i18n::t(msg).to_string());
            cx.notify();
            return;
        }
        self.quiet.apple.date_from = from;
        self.quiet.apple.date_to = to;
        self.quiet.apple.date_range_error = None;
        self.quiet.apple.scope_year = None;
        self.quiet.apple.scope_month = None;
        self.quiet.apple.date_jump_open = false;
        self.quiet.apple.timeline_limit = APPLE_TIMELINE_PAGE_SIZE;
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn render_apple_date_range_bar(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let from_ent = self.quiet.apple.date_from_input.clone();
        let to_ent = self.quiet.apple.date_to_input.clone();
        let has_range = self.quiet.apple.date_from.is_some() || self.quiet.apple.date_to.is_some();
        let field = |ent: Option<Entity<InputState>>| {
            let mut shell = div()
                .w(px(116.)).h(px(26.)).px(px(7.)).rounded(px(crate::palette::RADIUS_CONTROL))
                .bg(p.canvas).border_1().border_color(p.divider).flex().items_center().text_size(px(11.5));
            if let Some(e) = ent {
                shell = shell.child(div().flex_1().min_w(px(0.)).child(Input::new(&e).appearance(false)));
            }
            shell
        };
        let mut row = h_flex().w_full().flex_wrap().items_center().gap(px(6.)).pt(px(6.)).border_t_1().border_color(p.divider)
            .child(div().text_size(px(11.5)).text_color(p.text_secondary).child(crate::i18n::t("按日期范围筛选")))
            .child(div().ml(px(4.)).text_size(px(11.5)).text_color(p.text_tertiary).child(crate::i18n::t("从")))
            .child(field(from_ent))
            .child(div().text_size(px(11.5)).text_color(p.text_tertiary).child(crate::i18n::t("到")))
            .child(field(to_ent))
            .child(
                div().id("apple:range:apply").h(px(26.)).px(px(10.)).rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(p.text).text_color(p.canvas).flex().items_center().cursor_pointer()
                    .text_size(px(11.5)).font_weight(FontWeight::MEDIUM).hover(|h| h.opacity(0.88))
                    .child(crate::i18n::t("应用日期范围"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.apply_apple_date_range(window, cx))),
            );
        if has_range || self.quiet.apple.date_range_error.is_some() {
            row = row.child(
                div().id("apple:range:clear").h(px(26.)).px(px(9.)).rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(p.raised).border_1().border_color(p.divider).text_color(p.text_secondary)
                    .flex().items_center().cursor_pointer().text_size(px(11.5))
                    .hover(|h| h.bg(p.hover).text_color(p.text))
                    .child(crate::i18n::t("清除筛选"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.clear_apple_date_range(Some(window), cx);
                        this.quiet.apple.date_jump_open = false;
                        cx.notify();
                    })),
            );
        }
        let mut wrap = v_flex().w_full().gap(px(4.)).child(row);
        if let Some(err) = &self.quiet.apple.date_range_error {
            wrap = wrap.child(div().text_size(px(11.)).text_color(p.danger).child(err.clone()));
        }
        wrap
    }

    pub(super) fn render_apple_date_empty_state(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let has_non_date = self.quiet.apple.media_filter != AppleMediaFilter::All
            || self.quiet.apple.hide_screenshots
            || self.quiet.apple.recently_added_only
            || self.quiet.apple.imported_only
            || self.quiet.apple.selected_album_id.is_some();
        let title = if self.quiet.apple.imported_only {
            crate::i18n::t("当前资料库暂无已导入的匹配照片")
        } else if has_non_date {
            crate::i18n::t("没有符合筛选条件的照片")
        } else {
            crate::i18n::t("该日期范围内没有照片")
        };
        let detail = if self.quiet.apple.imported_only {
            crate::i18n::t("仅识别带 iCloud 照片来源记录的条目；此前导入的历史条目不含来源标识，无法自动归入。")
        } else {
            ""
        };
        let icon = if !has_non_date {
            IconName::Calendar
        } else if self.quiet.apple.selected_album_id.is_some()
            && self.quiet.apple.date_from.is_none() && self.quiet.apple.date_to.is_none()
            && self.quiet.apple.media_filter == AppleMediaFilter::All
            && !self.quiet.apple.hide_screenshots && !self.quiet.apple.recently_added_only && !self.quiet.apple.imported_only {
            IconName::Images
        } else { IconName::ListFilter };
        quiet_center_state(icon, title, detail, &p).child(
            div().id("apple:range:empty-clear").mt(px(4.)).px(px(12.)).py(px(5.)).rounded(px(crate::palette::RADIUS_CHIP))
                .cursor_pointer()
                .text_size(px(12.)).text_color(p.text_secondary).hover(|h| h.bg(p.hover).text_color(p.text))
                .child(crate::i18n::t("清除筛选"))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.clear_apple_date_range(Some(window), cx);
                    cx.notify();
                })),
        )
    }
}
