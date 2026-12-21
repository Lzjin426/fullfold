//! 首次建库后的浏览器扩展引导、跳过与设置内重看教程。
//!
//! 复用 `Welcome` 悬浮卡片壳、`settings_modal` 视觉原语、真实扩展目录与
//! `fullfold-bridge` 配对状态；Chrome / Edge 主推应用商店一键安装，离线 zip
//! 与本地解压加载作为无法访问商店时的手动兜底，不模拟连接。

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use std::sync::{Arc, OnceLock};

use crate::bg::Job;
use crate::state::models::Welcome;
use crate::ui::settings_modal::{
    button_shell, find_extension_dist_dir, group_surface, reveal_in_file_manager,
    SettingsButtonKind, SettingsStyle,
};
use crate::ui::widgets::icon_el;
use crate::{AppView, Spring};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GuideBrowser {
    Chrome,
    Edge,
    Brave,
    Other,
}

impl GuideBrowser {
    pub(crate) const ALL: [Self; 4] = [Self::Chrome, Self::Edge, Self::Brave, Self::Other];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Chrome => "Chrome",
            Self::Edge => "Edge",
            Self::Brave => "Brave",
            Self::Other => crate::i18n::t("其他浏览器"),
        }
    }

    fn brand_icon(self) -> Option<Arc<Image>> {
        const CHROME: &[u8] = include_bytes!("../../../../assets/icons/browser-chrome.png");
        const EDGE: &[u8] = include_bytes!("../../../../assets/icons/browser-edge.png");
        const BRAVE: &[u8] = include_bytes!("../../../../assets/icons/browser-brave.png");
        static CACHE_C: OnceLock<Arc<Image>> = OnceLock::new();
        static CACHE_E: OnceLock<Arc<Image>> = OnceLock::new();
        static CACHE_B: OnceLock<Arc<Image>> = OnceLock::new();
        let (slot, bytes): (&OnceLock<Arc<Image>>, &[u8]) = match self {
            Self::Chrome => (&CACHE_C, CHROME),
            Self::Edge => (&CACHE_E, EDGE),
            Self::Brave => (&CACHE_B, BRAVE),
            Self::Other => return None,
        };
        Some(slot.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))).clone())
    }

    pub(crate) fn extensions_url(self) -> Option<&'static str> {
        match self {
            Self::Chrome => Some("chrome://extensions"),
            Self::Edge => Some("edge://extensions"),
            Self::Brave => Some("brave://extensions"),
            Self::Other => None,
        }
    }

    fn store_install(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Chrome => Some((
                crate::extension_version::CHROME_WEB_STORE_URL,
                "从 Chrome 应用商店安装",
            )),
            Self::Edge => Some((
                crate::extension_version::EDGE_ADDONS_URL,
                "从 Edge 应用商店安装",
            )),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GuideStage {
    Home,
    Install(GuideBrowser),
    Connect,
    Code,
    Denied,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExtensionGuideState {
    pub stage: GuideStage,
    pub preview_ix: usize,
    pub replay: bool,
}

impl ExtensionGuideState {
    pub(crate) fn new(replay: bool) -> Self {
        Self {
            stage: GuideStage::Home,
            preview_ix: 0,
            replay,
        }
    }
}

/// 严格判定首次建库后是否自动弹出浏览器扩展引导：
/// 仅限全新安装且用户通过首次引导新建资料库、非性能/演示/假后端、且尚未配对连接；
/// 老用户打开/切库/恢复失效库，或全新安装时选择「打开已有资料库」一律不打扰。
pub(crate) fn should_open_extension_guide(
    fresh_install: bool,
    onboarding_new_lib: bool,
    perf: bool,
    pair_connected: bool,
) -> bool {
    fresh_install && onboarding_new_lib && !perf && !pair_connected
}

/// Esc 键回退路径：首页关闭并跳过，配对码页退回连接页，其余子页退回首页。
pub(crate) fn guide_escape_next(stage: GuideStage) -> Option<GuideStage> {
    match stage {
        GuideStage::Home => None,
        GuideStage::Code => Some(GuideStage::Connect),
        GuideStage::Install(_) | GuideStage::Connect | GuideStage::Denied => Some(GuideStage::Home),
    }
}

/// 6 位配对码格式化为 `XXX XXX`，无可用码时返回 `------`。
pub(crate) fn format_pair_code_display(code: Option<&str>) -> String {
    code.map(|c| {
        if c.len() == 6 {
            format!("{} {}", &c[..3], &c[3..])
        } else {
            c.to_string()
        }
    })
    .unwrap_or_else(|| "------".to_string())
}

fn guide_step_row(s: &SettingsStyle, num: usize, text: impl Into<SharedString>, extra: Option<Div>) -> Div {
    let mut body = v_flex().flex_1().min_w(px(0.)).gap(px(6.)).child(
        div()
            .text_size(px(12.5))
            .line_height(relative(1.55))
            .text_color(s.text)
            .child(text.into()),
    );
    if let Some(el) = extra {
        body = body.child(el);
    }
    h_flex()
        .w_full()
        .items_start()
        .gap(px(10.))
        .px(px(12.))
        .py(px(10.))
        .child(
            div()
                .w(px(20.))
                .h(px(20.))
                .rounded(px(10.))
                .flex_shrink_0()
                .bg(s.hover)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(s.text2)
                .child(num.to_string()),
        )
        .child(body)
}

impl AppView {
    pub(crate) fn welcome_is_extension_guide(&self) -> bool {
        self.welcome
            .as_ref()
            .is_some_and(|w| !w.closing && w.ext_guide.is_some())
    }

    pub(crate) fn open_extension_guide(&mut self, replay: bool) {
        self.dismiss_transient_overlays();
        if let Some(w) = &mut self.welcome {
            w.can_cancel = true;
            w.busy = false;
            w.error = None;
            w.created_new = false;
            w.name_input = None;
            w.name_sub = None;
            w.place_menu_open = false;
            w.ext_guide = Some(ExtensionGuideState::new(replay));
            if w.closing {
                w.closing = false;
                w.anim = Spring::new(0.0);
                w.anim.set(1.0);
            }
            return;
        }
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.welcome = Some(Welcome {
            anim,
            closing: false,
            busy: false,
            error: None,
            can_cancel: true,
            mode_new: false,
            created_new: false,
            ext_guide: Some(ExtensionGuideState::new(replay)),
            name_input: None,
            name_sub: None,
            name_text: crate::ui::onboarding::DEFAULT_LIBRARY_FOLDER.to_string(),
            name_dirty: false,
            parent_dir: None,
            place_menu_open: false,
            show_full_path: false,
        });
    }

    pub(crate) fn finish_extension_guide(&mut self, show_skip_hint: bool) {
        let replay = self
            .welcome
            .as_ref()
            .and_then(|w| w.ext_guide.as_ref())
            .is_some_and(|g| g.replay);
        if let Some(w) = &mut self.welcome {
            w.closing = true;
            w.anim.set(0.0);
        }
        if show_skip_hint && !replay && !self.pair_connected {
            self.show_notice(crate::i18n::t("稍后可从「设置 → 浏览器插件」连接").into());
        }
    }

    pub(crate) fn handle_extension_guide_escape(&mut self) -> bool {
        let Some(stage) = self
            .welcome
            .as_ref()
            .filter(|w| !w.closing)
            .and_then(|w| w.ext_guide.as_ref())
            .map(|g| g.stage)
        else {
            return false;
        };
        if let Some(next) = guide_escape_next(stage) {
            if let Some(g) = self.welcome.as_mut().and_then(|w| w.ext_guide.as_mut()) {
                g.stage = next;
            }
        } else {
            self.finish_extension_guide(true);
        }
        true
    }

    fn set_guide_stage(&mut self, stage: GuideStage, cx: &mut Context<Self>) {
        if let Some(g) = self.welcome.as_mut().and_then(|w| w.ext_guide.as_mut()) {
            g.stage = stage;
        }
        cx.notify();
    }

    fn guide_check_connection(&mut self, cx: &mut Context<Self>) {
        self.pair_conn_at = None;
        self.pair_connected = self.pair_connected_now();
        if self.pair_connected {
            self.show_notice(crate::i18n::t("插件连接正常").into());
        } else {
            self.show_notice(
                crate::i18n::t("还没有收到插件连接：确认浏览器已安装插件并完成配对").into(),
            );
        }
        cx.notify();
    }

    fn guide_btn(
        &self,
        key: &'static str,
        label: impl Into<SharedString>,
        kind: SettingsButtonKind,
        left_icon: Option<IconName>,
        right_icon: Option<IconName>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let s = SettingsStyle::for_palette(self.palette.is_dark);
        let hover = self.hover_value(key);
        let fg = match kind {
            SettingsButtonKind::Primary => s.ink_fg,
            _ => crate::palette::mix(s.text2, s.text_strong, hover),
        };
        let mut el = button_shell(&s, key, kind, hover, true)
            .h(px(30.))
            .px(px(11.))
            .gap(px(5.))
            .text_size(px(12.5))
            .text_color(fg)
            .cursor_pointer()
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }));
        if let Some(ic) = left_icon {
            el = el.child(icon_el(ic, 12.5, fg));
        }
        el = el.child(label.into());
        if let Some(ic) = right_icon {
            el = el.child(icon_el(ic, 12.5, fg));
        }
        el
    }

    fn guide_hint(s: &SettingsStyle, text: impl Into<SharedString>) -> Div {
        div()
            .px(px(4.))
            .text_size(px(12.))
            .line_height(relative(1.5))
            .text_color(s.text3)
            .child(text.into())
    }

    pub(crate) fn render_extension_guide(
        &mut self,
        guide: ExtensionGuideState,
        cx: &mut Context<Self>,
    ) -> Div {
        let s = SettingsStyle::for_palette(self.palette.is_dark);
        let lib_name = self
            .lib
            .as_ref()
            .and_then(|l| l.root.file_name())
            .and_then(|n| n.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| "Fullfold".to_string());
        let done_label = if guide.replay {
            crate::i18n::t("完成")
        } else {
            crate::i18n::t("进入资料库")
        };

        let (title_icon, title_text): (IconName, String) = match guide.stage {
            GuideStage::Home => (IconName::Globe, crate::i18n::t("安装浏览器扩展").to_string()),
            GuideStage::Install(b) => (
                IconName::Globe,
                crate::i18n::tf("在 {browser} 中安装", &[("browser", b.label().to_string())]),
            ),
            GuideStage::Connect => {
                if self.pair_connected {
                    (IconName::CircleCheck, crate::i18n::t("已连接").to_string())
                } else if self.pair_prompt.is_some() {
                    (IconName::Link, crate::i18n::t("允许连接吗？").to_string())
                } else {
                    (IconName::Link, crate::i18n::t("连接浏览器扩展").to_string())
                }
            }
            GuideStage::Code => (IconName::Keyboard, crate::i18n::t("使用配对码").to_string()),
            GuideStage::Denied => (IconName::CircleAlert, crate::i18n::t("已拒绝连接").to_string()),
        };

        let close_hover = self.hover_value("extg:close");
        let header = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .min_w(px(0.))
                    .child(icon_el(title_icon, 16., s.text_strong))
                    .child(
                        div()
                            .text_size(px(14.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .truncate()
                            .child(title_text),
                    ),
            )
            .child(
                div()
                    .id("extg:close")
                    .w(px(26.))
                    .h(px(26.))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(if close_hover > 0.01 { s.hover } else { s.group_bg })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::X, 13., s.text2))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("extg:close", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.finish_extension_guide(true);
                        this.grid_focus.focus(window, cx);
                        cx.notify();
                    })),
            );

        let body = match guide.stage {
            GuideStage::Home => self.render_guide_home(&s, &lib_name, guide.preview_ix, cx),
            GuideStage::Install(b) => self.render_guide_install(&s, b, cx),
            GuideStage::Connect => self.render_guide_connect(&s, &lib_name, done_label, cx),
            GuideStage::Code => self.render_guide_code(&s, &lib_name, done_label, cx),
            GuideStage::Denied => self.render_guide_denied(&s, done_label, cx),
        };

        v_flex().w_full().gap(px(12.)).child(header).child(body)
    }

    fn render_guide_home(
        &mut self,
        s: &SettingsStyle,
        lib_name: &str,
        preview_ix: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let tabs = [
            (
                IconName::Images,
                crate::i18n::t("收藏图片"),
                crate::i18n::t("右键或一键保存网页高清原图到图库，自动避开防盗链。"),
            ),
            (
                IconName::BookOpen,
                crate::i18n::t("剪藏网页"),
                crate::i18n::t("保存正文、配图与离线快照，支持 X 与小红书等常见站点。"),
            ),
            (
                IconName::Play,
                crate::i18n::t("收藏视频"),
                crate::i18n::t("在支持页面登记视频，随时在阅读器内按需下载与播放。"),
            ),
        ];
        let active_ix = preview_ix.min(tabs.len() - 1);
        let (active_icon, active_title, active_desc) = tabs[active_ix];

        let mut tab_bar = h_flex().w_full().justify_center().gap(px(4.)).pt(px(2.));
        for (ix, (ic, label, _)) in tabs.iter().enumerate() {
            let active = ix == active_ix;
            tab_bar = tab_bar.child(
                h_flex()
                    .id(("extg:tab", ix))
                    .h(px(26.))
                    .px(px(9.))
                    .gap(px(5.))
                    .rounded(px(7.))
                    .items_center()
                    .cursor_pointer()
                    .when(active, |d| d.bg(s.hover))
                    .hover(|d| d.bg(s.hover))
                    .child(icon_el(*ic, 12.5, if active { s.text_strong } else { s.text3 }))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(if active { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                            .text_color(if active { s.text_strong } else { s.text2 })
                            .child(*label),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(g) = this.welcome.as_mut().and_then(|w| w.ext_guide.as_mut()) {
                            g.preview_ix = ix;
                        }
                        cx.notify();
                    })),
            );
        }

        let preview = group_surface(s).p(px(12.)).gap(px(10.)).child(
            h_flex()
                .items_center()
                .gap(px(12.))
                .px(px(4.))
                .py(px(6.))
                .child(
                    div()
                        .w(px(36.))
                        .h(px(36.))
                        .rounded(px(10.))
                        .flex_shrink_0()
                        .bg(s.hover)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_el(active_icon, 18., s.text_strong)),
                )
                .child(
                    v_flex()
                        .gap(px(2.))
                        .min_w(px(0.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.text_strong)
                                .child(active_title),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(relative(1.45))
                                .text_color(s.text2)
                                .child(active_desc),
                        ),
                ),
        )
        .child(tab_bar);

        let mut choices = h_flex().w_full().p(px(6.)).gap(px(4.));
        for (ix, browser) in GuideBrowser::ALL.iter().enumerate() {
            let b = *browser;
            let badge: AnyElement = match b.brand_icon() {
                Some(icon) => div()
                    .w(px(26.))
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(img(icon).w(px(24.)).h(px(24.)).object_fit(ObjectFit::Contain))
                    .into_any_element(),
                None => div()
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(13.))
                    .bg(s.hover)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_el(IconName::Globe, 14., s.text2))
                    .into_any_element(),
            };
            choices = choices.child(
                v_flex()
                    .id(("extg:pick", ix))
                    .flex_1()
                    .h(px(64.))
                    .rounded(px(9.))
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .hover(|d| d.bg(s.hover))
                    .child(badge)
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(s.text)
                            .truncate()
                            .child(b.label()),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_guide_stage(GuideStage::Install(b), cx);
                    })),
            );
        }
        let browser_box = group_surface(s).child(choices);

        let hint = Self::guide_hint(
            s,
            crate::i18n::tf(
                "选择浏览器，把网页、图片和视频收藏到「{lib}」。",
                &[("lib", lib_name.to_string())],
            ),
        );

        let foot = h_flex()
            .w_full()
            .pt(px(2.))
            .items_center()
            .justify_between()
            .child(
                self.guide_btn("extg:skip", crate::i18n::t("暂时跳过"), SettingsButtonKind::Ghost, None, None, cx)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.finish_extension_guide(true);
                        this.grid_focus.focus(window, cx);
                        cx.notify();
                    })),
            )
            .child(
                self.guide_btn(
                    "extg:to-connect",
                    crate::i18n::t("已安装，连接扩展"),
                    SettingsButtonKind::Secondary,
                    None,
                    Some(IconName::ChevronRight),
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.pair_connected = this.pair_connected_now();
                    this.set_guide_stage(GuideStage::Connect, cx);
                })),
            );

        v_flex()
            .w_full()
            .gap(px(10.))
            .child(preview)
            .child(browser_box)
            .child(hint)
            .child(foot)
    }

    fn render_guide_install(
        &mut self,
        s: &SettingsStyle,
        browser: GuideBrowser,
        cx: &mut Context<Self>,
    ) -> Div {
        let ext_dir = find_extension_dist_dir();
        let mut step1_btns = h_flex().gap(px(6.)).flex_wrap();
        if let Some(dir) = ext_dir {
            step1_btns = step1_btns.child(
                self.guide_btn(
                    "extg:open-dir",
                    crate::i18n::t("打开文件夹"),
                    SettingsButtonKind::Secondary,
                    Some(IconName::FolderOpen),
                    None,
                    cx,
                )
                .h(px(26.))
                .text_size(px(11.5))
                .on_click(cx.listener(move |_, _: &ClickEvent, _, _| {
                    reveal_in_file_manager(&dir);
                })),
            );
        }
        step1_btns = step1_btns.child(
            self.guide_btn(
                "extg:download",
                crate::i18n::t("下载最新离线压缩包"),
                SettingsButtonKind::Ghost,
                Some(IconName::Download),
                None,
                cx,
            )
            .h(px(26.))
            .text_size(px(11.5))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.bg.send(Job::OpenUrl(
                    crate::extension_version::OFFLINE_EXTENSION_ZIP_URL.to_string(),
                ));
                cx.notify();
            })),
        );

        let (step2_text, step2_extra) = match browser.extensions_url() {
            Some(url) => {
                let copy_btn = h_flex().child(
                    self.guide_btn(
                        "extg:copy-url",
                        crate::i18n::t("复制地址"),
                        SettingsButtonKind::Secondary,
                        Some(IconName::Copy),
                        None,
                        cx,
                    )
                    .h(px(26.))
                    .text_size(px(11.5))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(url.to_string()));
                        this.show_notice(
                            crate::i18n::tf("已复制 {url}", &[("url", url.to_string())]).into(),
                        );
                        cx.notify();
                    })),
                );
                (
                    crate::i18n::tf("在 {url} 开启「开发者模式」。", &[("url", url.to_string())]),
                    Some(copy_btn),
                )
            }
            None => (
                crate::i18n::t("在浏览器的扩展管理页开启「开发者模式」。").to_string(),
                None,
            ),
        };

        let divider = || div().w_full().h(px(1.)).bg(s.divider);
        let steps_box = group_surface(s)
            .child(guide_step_row(
                s,
                1,
                crate::i18n::t("下载并解压 fullfold-extension-chromium-*.zip（无需 Node.js）。"),
                Some(step1_btns),
            ))
            .child(divider())
            .child(guide_step_row(s, 2, step2_text, step2_extra))
            .child(divider())
            .child(guide_step_row(
                s,
                3,
                crate::i18n::t("选择「加载已解压的扩展程序」，打开刚才的文件夹。"),
                None,
            ));

        let store_block = browser.store_install().map(|(url, label)| {
            let btn = self
                .guide_btn(
                    "extg:store-install",
                    crate::i18n::t(label),
                    SettingsButtonKind::Primary,
                    Some(IconName::ExternalLink),
                    None,
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.bg.send(Job::OpenUrl(url.to_string()));
                    cx.notify();
                }));
            v_flex()
                .w_full()
                .gap(px(6.))
                .child(btn)
                .child(Self::guide_hint(
                    s,
                    crate::i18n::t("安装后会自动完成连接；后续更新由商店静默完成。"),
                ))
        });

        let hint_text = if browser == GuideBrowser::Other {
            crate::i18n::t("适用于支持加载本地扩展的 Chromium 浏览器（如 Arc）。")
        } else if browser.store_install().is_some() {
            crate::i18n::t("无法访问商店时再按下方手动安装；手动安装不会自动更新。")
        } else {
            crate::i18n::t("按下方步骤手动加载已解压扩展，不会自动修改浏览器。")
        };

        let foot = h_flex()
            .w_full()
            .pt(px(2.))
            .items_center()
            .justify_between()
            .child(
                self.guide_btn("extg:back-home", crate::i18n::t("返回"), SettingsButtonKind::Ghost, Some(IconName::ArrowLeft), None, cx)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.set_guide_stage(GuideStage::Home, cx);
                    })),
            )
            .child(
                self.guide_btn(
                    "extg:installed-next",
                    crate::i18n::t("已安装，继续"),
                    SettingsButtonKind::Primary,
                    None,
                    Some(IconName::ChevronRight),
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.pair_connected = this.pair_connected_now();
                    this.set_guide_stage(GuideStage::Connect, cx);
                })),
            );

        let mut column = v_flex().w_full().gap(px(10.));
        if let Some(block) = store_block {
            column = column.child(block).child(Self::guide_hint(
                s,
                crate::i18n::t("或按下方方式手动安装"),
            ));
        }
        column
            .child(steps_box)
            .child(Self::guide_hint(s, hint_text))
            .child(foot)
    }
}

#[path = "onboarding_guide_pair.rs"]
mod pair;
