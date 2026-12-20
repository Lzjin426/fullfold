//! Native catalogue. Only compiled for desktop Dev, only mounted with a fake backend.
use super::{
    empty_state::*,
    menu, metrics as m,
    settings_modal::{SettingsStyle, rows},
    widgets::*,
};
use crate::*;
use gpui_kit::component::{input::Input, scroll::ScrollableElement, slider::Slider};

mod replay;

const PAGES: [&str; 8] = [
    "操作按钮",
    "输入与编辑",
    "选择与调节",
    "导航与布局",
    "菜单与弹窗",
    "内容与标注",
    "反馈与异常",
    "基础视觉",
];

pub(crate) struct Gallery {
    page: usize,
    input: Entity<InputState>,
    note: Entity<TextareaState>,
    dropdown: bool,
    samples: Option<std::path::PathBuf>,
    checked: bool,
    marked: bool,
    rating: u8,
    selected: usize,
    loading: bool,
    started: web_time::Instant,
}

impl Gallery {
    fn editing(&self, w: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(w)
            || self.note.read(cx).focus_handle(cx).is_focused(w)
    }
    pub(crate) fn start(
        fake: bool,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Option<Self> {
        if !fake
            || edition::current() != edition::Edition::Dev
            || std::env::var("FULLFOLD_CONTROLS").as_deref() != Ok("1")
        {
            return None;
        }
        if std::env::var("FULLFOLD_CONTROLS_SMOKE").as_deref() == Ok("1") {
            replay::run(window, cx);
        }
        Some(Self {
            page: 0,
            dropdown: false,
            note: cx.new(|cx| TextareaState::new(window, cx).placeholder("添加多行备注…")),
            input: cx.new(|cx| InputState::new(window, cx).placeholder("输入素材名称")),
            samples: std::env::var_os("FULLFOLD_CONTROLS_THUMBS").map(Into::into),
            checked: true,
            marked: false,
            rating: 3,
            selected: 0,
            loading: false,
            started: web_time::Instant::now(),
        })
    }
}

#[derive(Clone, Copy)]
enum Action {
    Page(usize),
    Theme,
    Toggle,
    Mark,
    Dropdown,
    Validate,
    Select(usize),
    Export,
    Load,
    Notice(&'static str),
}

fn row() -> Div {
    h_flex().items_center().flex_wrap().gap(px(m::SPACE_12))
}
fn section(p: &Palette, title: &'static str) -> Div {
    v_flex()
        .w_full()
        .flex_shrink_0()
        .gap(px(m::SPACE_16))
        .p(px(m::SPACE_20))
        .rounded(px(crate::palette::RADIUS_CARD))
        .bg(p.raised)
        .border_1()
        .border_color(p.card_border)
        .child(t_title_m().child(title))
}

impl AppView {
    fn gallery_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = self.controls_gallery.as_mut() else {
            return;
        };
        match action {
            Action::Page(i) => {
                g.page = i;
                g.dropdown = false;
                self.grid_focus.focus(window, cx);
            }
            Action::Mark => g.marked = !g.marked,
            Action::Validate => {
                let empty = g.input.read(cx).value().trim().is_empty();
                self.show_notice(
                    if empty {
                        "名称不能为空"
                    } else {
                        "名称可用"
                    }
                    .into(),
                );
            }
            Action::Toggle => g.checked = !g.checked,
            Action::Dropdown => g.dropdown = !g.dropdown,
            Action::Select(i) => {
                g.selected = i;
                g.dropdown = false;
            }
            Action::Theme => self.set_theme_pref(
                if self.palette.is_dark {
                    ThemePref::Light
                } else {
                    ThemePref::Dark
                },
                cx,
            ),
            Action::Notice(msg) => self.show_notice(msg.into()),
            Action::Load => {
                g.loading = !g.loading;
                g.started = web_time::Instant::now();
            }
            Action::Export => {
                if let Some(item) = self.collection.items.first() {
                    self.open_quiet_export_dialog(vec![item.id.clone()], window, cx)
                }
            }
        }
        cx.notify();
    }

    fn gallery_button(
        &self,
        key: &'static str,
        label: &'static str,
        kind: TextButtonKind,
        action: Action,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        text_button(&self.palette, key, kind, self.hover_value(key))
            .child(label)
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(
                cx.listener(move |this, _, window, cx| this.gallery_action(action, window, cx)),
            )
    }

    pub(crate) fn render_controls_gallery(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        use TextButtonKind::*;
        let p = self.palette;
        let g = self.controls_gallery.as_ref().unwrap();
        let page = g.page;
        let mut rail = v_flex()
            .w(px(206.))
            .h_full()
            .flex_shrink_0()
            .bg(p.sidebar)
            .p(px(m::SPACE_16))
            .pt(px(48.))
            .gap(px(m::SPACE_4))
            .child(t_title_l().mb(px(m::SPACE_16)).child("Fullfold Dev"));
        for (i, label) in PAGES.iter().enumerate() {
            rail = rail.child(
                h_flex()
                    .id(("control-page", i))
                    .items_center()
                    .h(px(m::CONTROL_TALL))
                    .px(px(m::SPACE_12))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .cursor_pointer()
                    .when(i == page, |d| {
                        d.bg(p.active).font_weight(FontWeight::MEDIUM)
                    })
                    .when(i != page, |d| d.hover(move |d| d.bg(p.hover)))
                    .child(format!("{}    {label}", i + 1))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.gallery_action(Action::Page(i), w, cx)
                    })),
            );
        }
        rail = rail.child(div().flex_1()).child(
            t_caption()
                .text_color(p.text_tertiary)
                .child("← → 切换分组 · T 切换明暗"),
        );
        let mut body = v_flex()
            .id(("controls-body", page))
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .p(px(m::SPACE_32))
            .gap(px(m::SPACE_20))
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(t_title_l().child(PAGES[page]))
                    .child(self.gallery_button(
                        "cg-theme",
                        if p.is_dark { "浅色" } else { "深色" },
                        Secondary,
                        Action::Theme,
                        cx,
                    )),
            );
        let s = SettingsStyle::for_palette(p.is_dark);
        match page {
            0 => {
                body = body
                    .child(
                        section(&p, "按钮层级").child(
                            row()
                                .child(self.gallery_button(
                                    "cg-save",
                                    "保存",
                                    Primary,
                                    Action::Notice("已保存示例"),
                                    cx,
                                ))
                                .child(self.gallery_button(
                                    "cg-cancel",
                                    "取消",
                                    Secondary,
                                    Action::Notice("已取消"),
                                    cx,
                                ))
                                .child(self.gallery_button(
                                    "cg-skip",
                                    "稍后",
                                    Ghost,
                                    Action::Notice("已跳过"),
                                    cx,
                                ))
                                .child(self.gallery_button(
                                    "cg-remove",
                                    "移除",
                                    DangerSoft,
                                    Action::Notice("已移除示例"),
                                    cx,
                                ))
                                .child(self.gallery_button(
                                    "cg-delete",
                                    "删除",
                                    Danger,
                                    Action::Notice("已删除示例"),
                                    cx,
                                )),
                        ),
                    )
                    .child(
                        section(&p, "主按钮与次按钮").child(
                            row()
                                .child(self.gallery_button(
                                    "cg-export",
                                    "导出到 Quiet",
                                    Primary,
                                    Action::Export,
                                    cx,
                                ))
                                .child(
                                    rows::button_shell(
                                        &s,
                                        "cg-disabled",
                                        rows::SettingsButtonKind::Primary,
                                        0.,
                                        false,
                                    )
                                    .child("不可用"),
                                )
                                .child(
                                    rows::button_shell(
                                        &s,
                                        "cg-disabled2",
                                        rows::SettingsButtonKind::Secondary,
                                        0.,
                                        false,
                                    )
                                    .child("不可用"),
                                ),
                        ),
                    );
            }
            1 => {
                let input = &g.input;
                let focused = input.read(cx).focus_handle(cx).is_focused(window);

                body = body.child(
                    section(&p, "编辑名称")
                        .child(
                            row()
                                .child(
                                    rows::input_shell(&s, rows::ControlWidth::Wide)
                                        .h(px(m::CONTROL_TALL))
                                        .when(focused, |d| d.border_color(p.accent))
                                        .child(Input::new(input).appearance(false)),
                                )
                                .child(self.gallery_button(
                                    "cg-validate",
                                    "检查名称",
                                    Primary,
                                    Action::Validate,
                                    cx,
                                )),
                        )
                        .child(
                            rows::input_shell(&s, rows::ControlWidth::Wide)
                                .h(px(88.))
                                .py(px(m::SPACE_6))
                                .when(g.note.read(cx).focus_handle(cx).is_focused(window), |d| {
                                    d.border_color(p.accent)
                                })
                                .child(
                                    gpui_kit::component::input::Textarea::new(&g.note)
                                        .appearance(false)
                                        .h(px(72.)),
                                ),
                        )
                        .child(
                            t_caption()
                                .text_color(p.text_secondary)
                                .child("按 Esc 离开输入框"),
                        ),
                );
            }
            2 | 3 => {
                let mut seg = rows::neutral_seg(&s);
                for (i, label) in ["网格", "列表", "时间线"].iter().enumerate() {
                    let key = format!("cg-seg-{i}");
                    seg = seg.child(
                        rows::neutral_seg_option(
                            &s,
                            key.clone(),
                            *label,
                            g.selected == i,
                            self.hover_value(&key),
                        )
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify()
                        }))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.gallery_action(Action::Select(i), w, cx)
                        })),
                    );
                }
                if page == 2 {
                    body = body.child(
                        section(&p, "视图偏好")
                            .child(
                                row()
                                    .id("cg-toggle")
                                    .cursor_pointer()
                                    .child("显示标注")
                                    .child(toggle_switch(&p, g.checked))
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.gallery_action(Action::Toggle, w, cx)
                                    })),
                            )
                            .child(
                                row()
                                    .id("cg-check")
                                    .cursor_pointer()
                                    .child(checkbox_visual(g.marked, &p))
                                    .child("只看收藏")
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.gallery_action(Action::Mark, w, cx)
                                    })),
                            )
                            .child(
                                row()
                                    .child("缩放")
                                    .child(
                                        Slider::new(&self.apple_zoom_slider)
                                            .w(px(210.))
                                            .h(px(m::SPACE_20))
                                            .text_color(p.text),
                                    )
                                    .child(format!("{:.0} px", self.navigation.tile_scale)),
                            ),
                    );
                } else {
                    let mut tools = pill_group(&p);
                    for (key, icon, label, idx) in [
                        ("cg-folder", IconName::Folder, "图库素材", 5),
                        ("cg-tag", IconName::Tag, "编辑名称", 1),
                        ("cg-alert", IconName::CircleAlert, "查看异常", 6),
                    ] {
                        tools = tools.child(
                            self.pill_inner_btn_tipped(key, icon, false, true, false, label, None)
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    this.set_hover_target(key, if *h { 1. } else { 0. });
                                    cx.notify()
                                }))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.gallery_action(Action::Page(idx), w, cx)
                                })),
                        );
                    }
                    body = body.child(section(&p, "工具栏").child(row().child(tools)));
                    let mut list = v_flex().id("cg-scroll").h(px(210.)).gap(px(m::SPACE_8));
                    for item in self.collection.items.iter().take(32) {
                        list = list.child(t_body().flex_shrink_0().child(item.title.clone()));
                    }
                    body =
                        body.child(section(&p, "独立滚动区域").child(list.overflow_y_scrollbar()));
                }
                body = body.child(
                    section(&p, "分段导航").child(
                        row()
                            .child(seg)
                            .child(["网格视图", "列表视图", "时间线视图"][g.selected]),
                    ),
                );
            }
            4 => {
                let choices = ["网格", "列表", "时间线"];
                let mut dropdown = div().relative().child(
                    rows::select_trigger(
                        &s,
                        "cg-dropdown",
                        choices[g.selected],
                        if g.dropdown { 1. } else { 0. },
                    )
                    .on_click(
                        cx.listener(|this, _, w, cx| this.gallery_action(Action::Dropdown, w, cx)),
                    ),
                );
                if g.dropdown {
                    let options = choices.iter().enumerate().map(|(idx, label)| {
                        rows::select_option_row(
                            &s,
                            &format!("cg-opt-{idx}"),
                            *label,
                            idx == g.selected,
                            0.,
                        )
                        .hover(move |d| d.bg(p.hover))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.gallery_action(Action::Select(idx), w, cx)
                        }))
                    });
                    dropdown = dropdown.child(rows::select_popover(&s, options));
                }
                body = body.child(section(&p, "下拉选择").child(row().child(dropdown)));
                let mut panel = menu::menu_panel("cg-menu", m::menu::WIDTH);
                for (key, icon, label, action) in [
                    ("cg-open", IconName::Folder, "导出到 Quiet", Action::Export),
                    ("cg-edit", IconName::Search, "编辑名称", Action::Page(1)),
                ] {
                    panel.push(
                        menu::menu_item(
                            key,
                            icon,
                            label,
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(
                            cx.listener(move |this, _, w, cx| this.gallery_action(action, w, cx)),
                        ),
                        m::menu::ROW_H,
                    );
                }
                body = body.child(
                    section(&p, "菜单与居中表单")
                        .child(row().child(panel.render(&p)).child(self.gallery_button(
                            "cg-dialog",
                            "打开导出弹窗",
                            Primary,
                            Action::Export,
                            cx,
                        )))
                        .child(t_caption().child("悬停展开三个导出目标，移出收回。按 Esc 关闭。")),
                );
            }
            5 => {
                let mut cards = row();
                let items = self
                    .collection
                    .items
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>();
                // The in-memory backend has no originals. The candidate bundles three
                // pre-scaled samples and feeds them through the normal thumbnail cache.
                let samples = g.samples.clone();
                let rating = g.rating;
                for (i, item) in items.iter().enumerate() {
                    self.presentation.thumb_faded.insert(item.id.clone());
                    if let Some(dir) = samples.as_ref()
                        && self.library.thumbs.get(&item.id, 512).is_none()
                    {
                        self.library.thumbs.insert(
                            item.id.clone(),
                            512,
                            dir.join(format!("{i}.jpg")),
                        );
                    }
                    cards = cards.child(
                        v_flex()
                            .w(px(180.))
                            .gap(px(m::SPACE_8))
                            .child(self.tile(i, item, 130., window, cx).w_full())
                            .child(t_caption().truncate().child(item.title.clone())),
                    );
                }
                body = body.child(
                    section(&p, "图库素材")
                        .child(cards.image_cache(self.library.image_cache.clone()))
                        .child(row().child(pill("收藏", &p)).child(pill("参考资料", &p)))
                        .child(row().child("评分").child(self.rating_stars(
                            rating,
                            false,
                            |this, star, cx| {
                                if let Some(g) = this.controls_gallery.as_mut() {
                                    g.rating = crate::app::rating::rating_click_value(
                                        g.rating, false, star,
                                    );
                                    cx.notify();
                                }
                            },
                            cx,
                        ))),
                );
            }
            6 => {
                let context = EmptyContext {
                    space: self.space,
                    nav: &NavSel::All,
                    total_in_space: 1,
                    search_text: "",
                    filter_count: 0,
                    load_error: None,
                };
                let spec = EmptyStateSpec::for_context(
                    EmptyScene::InboxClear,
                    EmptyStateSize::Card,
                    &context,
                );
                let mut status = section(&p, "保存与恢复").child(
                    row()
                        .child(self.gallery_button(
                            "cg-toast",
                            "显示保存提示",
                            Secondary,
                            Action::Notice("已保存示例"),
                            cx,
                        ))
                        .child(self.gallery_button(
                            "cg-retry",
                            if g.loading {
                                "停止加载"
                            } else {
                                "重新加载"
                            },
                            Primary,
                            Action::Load,
                            cx,
                        )),
                );
                if g.loading {
                    let motion = crate::motion::ui_motion_enabled() && !cx.reduce_motion();
                    let phase = if motion {
                        window.request_animation_frame();
                        super::skeleton::shimmer_phase(g.started, web_time::Instant::now())
                    } else {
                        0.
                    };
                    status = status.child(super::skeleton::skeleton_list_row(&p, 320., 52., phase));
                } else {
                    status = status.child(inline_status(
                        &p,
                        p.danger,
                        "加载失败，请检查文件位置后重试。",
                    ));
                }
                body = body.child(status).child(
                    section(&p, "空状态").child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(130.))
                            .child(render_empty_state(&p, &spec, (0., 0.), cx)),
                    ),
                );
            }
            _ => {
                let mut colors = row();
                for (label, c) in [
                    ("正文", p.text),
                    ("辅助", p.text_secondary),
                    ("强调", p.accent),
                    ("成功", p.success),
                    ("危险", p.danger),
                    ("分隔", p.divider),
                ] {
                    colors = colors.child(
                        v_flex()
                            .gap(px(m::SPACE_6))
                            .child(
                                div()
                                    .size(px(m::SPACE_32))
                                    .rounded(px(crate::palette::RADIUS_CONTROL))
                                    .bg(c),
                            )
                            .child(t_caption().child(label)),
                    );
                }
                body = body
                    .child(section(&p, "界面用色").child(colors))
                    .child(
                        section(&p, "字阶与图标").child(
                            row()
                                .child(t_title_l().child("标题"))
                                .child(t_title_m().child("分组"))
                                .child(t_body().child("正文"))
                                .child(t_caption().child("说明"))
                                .child(icon_el(IconName::Folder, m::ICON_TOOLBAR, p.text)),
                        ),
                    )
                    .child(
                        section(&p, "圆角、阴影与动效").child(
                            row()
                                .child(self.gallery_button(
                                    "cg-motion",
                                    "悬停或按下",
                                    Secondary,
                                    Action::Notice("已点击"),
                                    cx,
                                ))
                                .child(format!(
                                    "悬停 {} ms · 分段 {} ms · 弹窗 {} ms",
                                    motion::HOVER_MS,
                                    motion::SEG_SLIDE_MS,
                                    motion::OVERLAY_IN_MS
                                )),
                        ),
                    );
            }
        }
        div()
            .size_full()
            .relative()
            .track_focus(&self.grid_focus)
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, w, cx| {
                if ev.keystroke.key == "escape"
                    && this
                        .controls_gallery
                        .as_ref()
                        .is_some_and(|g| g.editing(w, cx))
                {
                    this.grid_focus.focus(w, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, w, cx| {
                if this.quiet_integration.quiet_dialog.is_some()
                    || this.window_controls.settings_tab.is_some()
                    || this.navigation.context_menu.is_some()
                    || this.modal.image_preview.is_some()
                {
                    this.handle_key(ev, w, cx);
                    return;
                }
                let Some(g) = this.controls_gallery.as_ref() else {
                    return;
                };
                let key = ev.keystroke.key.as_str();
                if key == "escape" {
                    if g.dropdown {
                        this.gallery_action(Action::Dropdown, w, cx);
                    }
                    this.grid_focus.focus(w, cx);
                    cx.notify();
                    return;
                }
                if g.editing(w, cx) {
                    return;
                }
                let action = match key {
                    "left" => Action::Page((g.page + PAGES.len() - 1) % PAGES.len()),
                    "right" => Action::Page((g.page + 1) % PAGES.len()),
                    "t" => Action::Theme,
                    "space" if g.page == 2 => Action::Toggle,
                    "enter" if g.page == 4 => Action::Export,
                    _ => return,
                };
                this.gallery_action(action, w, cx);
            }))
            .child(
                h_flex()
                    .size_full()
                    .bg(p.canvas)
                    .text_color(p.text)
                    .text_size(px(m::TEXT_BODY))
                    .child(rail)
                    .child(body.overflow_y_scrollbar()),
            )
            .children(self.render_context_menu(window, cx))
            .children(self.render_image_preview(window, cx))
            .children(self.render_settings_modal(window, cx))
            .children(self.render_quiet_export_dialog(window, cx))
            .children(self.render_notice_layers(window, cx))
    }
}
