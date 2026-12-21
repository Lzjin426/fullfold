//! iCloud 日期、筛选、更多。按同一动作表生成鼠标入口和键盘顺序。
use super::apple_header_controls::{HeaderMenu, MenuKeys, month_label};
use super::apple_header_layout::AppleHeaderLayout;
use super::apple_timeline::format_active_date_range;
use super::*;
use crate::i18n::t;
use crate::state::quiet::ApplePhotosState;
use crate::ui::menu::{
    menu_item, menu_item_checked, menu_panel, menu_scroll_viewport, menu_section, menu_sep,
};

const MENU_WIDTH: f32 = 264.;
const DATE_WIDTH: f32 = 336.;
const RECENT_MONTHS: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeaderAction {
    Back,
    Forward,
    Mode(AppleDateMode),
    Layout(AppleLayoutMode),
    Top,
    Refresh,
    Saver(bool),
    Manage,
    Media(AppleMediaFilter),
    Hide,
    Recent,
    Imported,
    Clear,
    AllDates,
    Years,
    Year(i32),
    Month(i32, u32),
}

enum Entry {
    Heading(String),
    Separator,
    Row(HeaderAction, IconName, String, Option<bool>),
    Range,
}

impl ApplePhotosState {
    pub(super) fn header_filters(&self) -> impl Iterator<Item = String> + '_ {
        let media = match self.media_filter {
            AppleMediaFilter::All => None,
            AppleMediaFilter::Videos => Some("视频"),
            AppleMediaFilter::Screenshots => Some("截屏"),
        };
        let labels = [
            media,
            self.hide_screenshots.then_some("隐藏截屏"),
            self.recently_added_only.then_some("最近添加"),
            self.imported_only.then_some("已导入主图库"),
        ];
        labels
            .into_iter()
            .flatten()
            .map(|label| t(label).to_string())
            .chain(
                self.scope_month
                    .map(|(y, m)| month_label(y, m, true))
                    .or_else(|| self.scope_year.map(|y| y.to_string())),
            )
            .chain(format_active_date_range(self.date_from, self.date_to))
    }

    fn filter_entries(&self, entries: &mut Vec<Entry>) {
        use Entry::*;
        let summary = self.header_filters().collect::<Vec<_>>();
        for line in summary.chunks(2) {
            entries.push(Heading(line.join(" · ")));
        }
        entries.push(Heading(t("媒体类型").into()));
        for (media, icon, label) in [
            (AppleMediaFilter::All, IconName::Images, "全部"),
            (AppleMediaFilter::Videos, IconName::Video, "视频"),
            (AppleMediaFilter::Screenshots, IconName::Image, "截屏"),
        ] {
            entries.push(Row(
                HeaderAction::Media(media),
                icon,
                t(label).into(),
                Some(self.media_filter == media),
            ));
        }
        entries.push(Separator);
        for (action, icon, label, checked) in [
            (
                HeaderAction::Hide,
                IconName::ImageOff,
                "隐藏截屏",
                self.hide_screenshots,
            ),
            (
                HeaderAction::Recent,
                IconName::FileClock,
                "最近添加",
                self.recently_added_only,
            ),
            (
                HeaderAction::Imported,
                IconName::Inbox,
                "已导入主图库",
                self.imported_only,
            ),
        ] {
            entries.push(Row(action, icon, t(label).into(), Some(checked)));
        }
        if !summary.is_empty() {
            entries.push(Separator);
            entries.push(Row(
                HeaderAction::Clear,
                IconName::RotateCcw,
                t("清除筛选").into(),
                None,
            ));
        }
    }

    fn more_entries(&self, layout: AppleHeaderLayout, saver: bool, history: bool) -> Vec<Entry> {
        use Entry::*;
        let mut entries = vec![];
        if history && layout.merge_history {
            entries.push(Row(
                HeaderAction::Back,
                IconName::ChevronLeft,
                t("后退").into(),
                None,
            ));
            entries.push(Row(
                HeaderAction::Forward,
                IconName::ChevronRight,
                t("前进").into(),
                None,
            ));
            entries.push(Separator);
        }
        if layout.merge_filter {
            self.filter_entries(&mut entries);
            entries.push(Separator);
        }
        entries.push(Heading(t("浏览方式").into()));
        for mode in AppleDateMode::ALL {
            let icon = match mode {
                AppleDateMode::Year => IconName::Calendar,
                AppleDateMode::Month => IconName::LayoutGrid,
                AppleDateMode::Day => IconName::Rows3,
                AppleDateMode::Continuous => IconName::Images,
            };
            entries.push(Row(
                HeaderAction::Mode(mode),
                icon,
                mode.label().into(),
                Some(self.date_mode == mode),
            ));
        }
        entries.push(Separator);
        entries.push(Heading(t("照片排列").into()));
        for layout in AppleLayoutMode::ALL {
            let icon = match layout {
                AppleLayoutMode::Justified => IconName::Rows3,
                AppleLayoutMode::Masonry => IconName::LayoutGrid,
                AppleLayoutMode::Square => IconName::Images,
            };
            entries.push(Row(
                HeaderAction::Layout(layout),
                icon,
                layout.label().into(),
                Some(self.layout_mode == layout),
            ));
        }
        entries.push(Separator);
        entries.push(Row(
            HeaderAction::Top,
            IconName::ArrowUp,
            t("回到顶部").into(),
            None,
        ));
        entries.push(Row(
            HeaderAction::Refresh,
            IconName::RefreshCw,
            t("刷新照片库").into(),
            None,
        ));
        entries.push(Separator);
        entries.push(Heading("iCloud".into()));
        entries.push(Row(
            HeaderAction::Saver(false),
            IconName::Cloud,
            t("自动加载").into(),
            Some(!saver),
        ));
        entries.push(Row(
            HeaderAction::Saver(true),
            IconName::CloudOff,
            t("省流量模式").into(),
            Some(saver),
        ));
        if self.permission.is_limited() {
            entries.push(Row(
                HeaderAction::Manage,
                IconName::CircleAlert,
                t("管理可访问照片").into(),
                None,
            ));
        }
        entries
    }

    fn date_entries(&self, anchor: Option<(i32, u32, u32)>) -> Vec<Entry> {
        use Entry::*;
        let all = self.date_from.is_none()
            && self.date_to.is_none()
            && self.scope_year.is_none()
            && self.scope_month.is_none();
        let mut entries = vec![
            Row(
                HeaderAction::AllDates,
                IconName::Calendar,
                t("全部日期").into(),
                Some(all),
            ),
            Row(
                HeaderAction::Years,
                IconName::ChevronLeft,
                t("返回年份视图").into(),
                None,
            ),
        ];
        if let Some(year) = self
            .scope_year
            .or(self.scope_month.map(|d| d.0))
            .or(anchor.map(|d| d.0))
        {
            entries.push(Row(
                HeaderAction::Year(year),
                IconName::LayoutGrid,
                crate::i18n::tf("{year}年", &[("year", year.to_string())]),
                None,
            ));
        }
        entries.push(Range);
        let months = self.timeline.year_months();
        if !months.is_empty() {
            entries.push(Heading(t("跳转日期").into()));
            for &(y, m, _) in months.iter().take(RECENT_MONTHS) {
                entries.push(Row(
                    HeaderAction::Month(y, m),
                    IconName::Calendar,
                    month_label(y, m, false),
                    Some(self.scope_month == Some((y, m))),
                ));
            }
        }
        entries
    }
}

impl AppView {
    pub(super) fn clear_apple_header_filters(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 相簿是侧栏导航，不属于临时筛选。
        let album = self.quiet.apple.selected_album_id.take();
        self.clear_apple_date_range(Some(window), cx);
        self.quiet.apple.selected_album_id = album;
    }

    fn run_apple_header_action(
        &mut self,
        action: HeaderAction,
        trigger: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use HeaderAction::*;
        let stay = matches!(action, Media(_) | Hide | Recent | Imported);
        if !stay {
            self.close_apple_menus();
            trigger.focus(window, cx);
        }
        let a = &mut self.quiet.apple;
        match action {
            Back => self.hist_back(window, cx),
            Forward => self.hist_forward(window, cx),
            Mode(mode) => {
                a.date_mode = mode;
                if matches!(mode, AppleDateMode::Year | AppleDateMode::Continuous) {
                    a.scope_year = None;
                }
                if mode != AppleDateMode::Day {
                    a.scope_month = None;
                }
            }
            Layout(layout) => {
                a.layout_mode = layout;
                a.aspect_rows = layout != AppleLayoutMode::Square;
                if matches!(a.date_mode, AppleDateMode::Year | AppleDateMode::Month) {
                    a.date_mode = AppleDateMode::Day;
                }
            }
            Top => self.quiet.pending_scroll_y = Some(0.),
            Refresh => {
                if !self.quiet.pending
                    && let crate::NavSel::QuietRepo(id) = self.navigation.nav.clone()
                {
                    self.quiet.thumbs.clear_apple_failures();
                    self.quiet.apple.invalidate_auto_failures();
                    self.request_quiet_repo_refresh(&id);
                    self.show_notice(t("正在刷新外部仓库…").into());
                }
            }
            Saver(saver) => self.set_apple_photos_data_saver(saver, cx),
            Manage => self.open_apple_photos_settings(cx),
            Media(media) => {
                a.media_filter = media;
                if media == AppleMediaFilter::Screenshots {
                    a.hide_screenshots = false;
                }
            }
            Hide => {
                a.hide_screenshots = !a.hide_screenshots;
                if a.hide_screenshots && a.media_filter == AppleMediaFilter::Screenshots {
                    a.media_filter = AppleMediaFilter::All;
                }
            }
            Recent => {
                a.recently_added_only = !a.recently_added_only;
                if a.recently_added_only && !a.albums_loaded {
                    self.request_apple_albums(false);
                }
            }
            Imported => {
                a.imported_only = !a.imported_only;
                if a.imported_only {
                    self.ensure_apple_imported_fresh();
                }
            }
            Clear => {
                self.clear_apple_header_filters(window, cx);
                trigger.focus(window, cx);
            }
            AllDates => self.clear_apple_date_scope(Some(window), cx),
            Years => {
                a.date_mode = AppleDateMode::Year;
                a.scope_year = None;
                a.scope_month = None;
            }
            Year(y) => {
                a.date_mode = AppleDateMode::Month;
                a.scope_year = Some(y);
                a.scope_month = None;
            }
            Month(y, m) => {
                self.clear_apple_date_scope(Some(window), cx);
                self.quiet.apple.date_mode = AppleDateMode::Day;
                self.quiet.apple.scope_year = Some(y);
                self.quiet.apple.scope_month = Some((y, m));
                self.quiet.pending_scroll_y = Some(0.);
            }
        }
        cx.notify();
    }

    pub(super) fn build_apple_menu(
        &mut self,
        kind: HeaderMenu,
        layout: AppleHeaderLayout,
        trigger: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, MenuKeys) {
        let p = self.palette;
        let a = &self.quiet.apple;
        let entries = match kind {
            HeaderMenu::Date => a.date_entries(self.apple_header_anchor_ymd()),
            HeaderMenu::Filter => {
                let mut entries = vec![];
                a.filter_entries(&mut entries);
                entries
            }
            HeaderMenu::More => a.more_entries(
                layout,
                self.settings.apple_photos_data_saver,
                self.space == crate::AppSpace::Gallery,
            ),
        };
        let width = if kind == HeaderMenu::Date {
            DATE_WIDTH
        } else {
            MENU_WIDTH
        };
        let width =
            width.min(window.viewport_size().width.as_f32() - 2. * crate::overlay_pos::SAFE_MARGIN);
        let max_h = (self.viewport_h
            - self.apple_header_height()
            - crate::overlay_pos::SAFE_MARGIN
            - crate::overlay_pos::TRIGGER_GAP)
            .clamp(metrics::menu::ROW_H, 480.);
        let id = kind.key();
        let scroll = window
            .use_keyed_state(format!("{id}:scroll"), cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let mut keys = MenuKeys {
            rows: Vec::new(),
            scroll,
        };
        let mut body = v_flex()
            .id(format!("{id}:items"))
            .max_h(px(menu_scroll_viewport(max_h)))
            .overflow_y_scroll()
            .track_scroll(&keys.scroll);
        for (index, entry) in entries.into_iter().enumerate() {
            match entry {
                Entry::Heading(label) => body = body.child(menu_section(label, &p)),
                Entry::Separator => body = body.child(menu_sep(&p)),
                Entry::Range => {
                    for input in [&a.date_from_input, &a.date_to_input].into_iter().flatten() {
                        keys.rows.push((input.read(cx).focus_handle(cx), index));
                    }
                    let target = trigger.clone();
                    body = body.child(
                        self.render_apple_date_range_bar(cx)
                            .flex_shrink_0()
                            .id("apple:range:panel")
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                if !this.quiet.apple.date_jump_open {
                                    target.focus(window, cx);
                                }
                            })),
                    );
                }
                Entry::Row(action, icon, label, checked) => {
                    let key = format!("apple:menu:{action:?}");
                    let hover = self.hover_value(&key);
                    let enabled = match action {
                        HeaderAction::Back => self.can_go_back(),
                        HeaderAction::Forward => self.can_go_forward(),
                        HeaderAction::Refresh => !self.quiet.pending,
                        _ => true,
                    };
                    let row = match checked {
                        Some(value)
                            if matches!(
                                action,
                                HeaderAction::Hide | HeaderAction::Recent | HeaderAction::Imported
                            ) =>
                        {
                            menu_item(&key, icon, label, None, false, &p, hover, cx)
                                .child(toggle_switch(&p, value))
                        }
                        Some(value) => menu_item_checked(&key, icon, label, value, &p, hover, cx),
                        None => menu_item(&key, icon, label, None, false, &p, hover, cx),
                    };
                    if enabled {
                        let handle = window
                            .use_keyed_state(key, cx, |_, cx| cx.focus_handle())
                            .read(cx)
                            .clone();
                        keys.rows.push((handle.clone(), index));
                        let target = trigger.clone();
                        body = body.child(row.track_focus(&handle).on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.run_apple_header_action(action, &target, window, cx);
                            },
                        )));
                    } else {
                        body = body.child(row.opacity(0.45).cursor_default());
                    }
                }
            }
        }
        let mut panel = menu_panel("apple-header-menu", width);
        panel.block();
        panel.push(body, max_h);
        (panel.render(&p), keys)
    }

    /// 只拦截中栏内容的外点，菜单本体绘制在其真实触发钮的延迟层。
    pub(super) fn render_apple_menu_overlay(
        &self,
        trigger: FocusHandle,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .absolute()
            .top(px(self.apple_header_height()))
            .left_0()
            .right_0()
            .bottom_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.close_apple_menus();
                    trigger.focus(window, cx);
                    cx.notify();
                }),
            )
            .on_scroll(|_, _, cx| cx.stop_propagation())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/apple_header_tabs_tests.rs"]
mod tests;
