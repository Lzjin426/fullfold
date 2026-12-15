//! 网页演示入口（wasm32）：与桌面版共用同一套界面代码，只替换平台底座。
//!
//! 浏览器里没有系统字体与本地磁盘：
//! - 字体随演示包分发，打开窗口前预取并注册；CJK 走浏览器 Canvas 文本回退；
//! - 图库由 `web_demo::DemoBackend` 提供（全部驻留内存，刷新复位）；
//! - 缩略图/原图/正文图片都是同源静态资源，经演示库的伪路径映射成 URL。
//!
//! 由 `crates/web` 的 `#[wasm_bindgen(start)]` 入口调用。

use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::web::{CanvasFontFallback, WebBackendPreference, WebPlatform};
use gpui_kit::*;

use crate::AppView;
use crate::api::Backend;
use crate::bg::Job;
use crate::i18n::Lang;
use crate::web_demo::fetch_bytes;

/// 首屏绘制依赖的字体（与 `dist/web-demo/fonts/` 下的文件一一对应）。
const FONTS: &[&str] = &[
    "Inter-Regular.ttf",
    "Inter-Medium.ttf",
    "Inter-SemiBold.ttf",
    "Inter-Bold.ttf",
    "JetBrainsMono-Regular.ttf",
];

/// 页面所在目录的绝对 URL（以 `/` 结尾）。
fn page_base() -> String {
    let href = web_sys::window()
        .and_then(|w| w.location().href().ok())
        .unwrap_or_default();
    let href = href
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_string();
    if href.ends_with('/') {
        href
    } else {
        href.rsplit_once('/')
            .map(|(head, _)| format!("{head}/"))
            .unwrap_or_else(|| "/".to_string())
    }
}

fn console_warn(message: &str) {
    web_sys::console::warn_1(&wasm_bindgen::JsValue::from_str(message));
}

/// 画布是真透明的：把应用当前深浅主题同步到页面（body 天光是侧栏背后的底色），
/// 独立页在应用内切换主题时背景会跟着换，不会透出上一档的底色。
pub(crate) fn sync_page_theme(dark: bool) {
    let Some(html) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
    else {
        return;
    };
    if dark {
        let _ = html.set_attribute("data-theme", "dark");
    } else {
        let _ = html.remove_attribute("data-theme");
    }
}

thread_local! {
    /// 宿主页最近一次通知的视口可见性；默认可见（单独打开演示页时无人通知）。
    static DEMO_VISIBLE: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// AppView 离屏休眠唤醒通道；只允许一个消费者（窗口重建时旧接收端自然断开）。
    static DEMO_VISIBILITY_TX: std::cell::RefCell<Option<async_channel::Sender<bool>>> =
        const { std::cell::RefCell::new(None) };
    /// 官网父页面语言切换通道；`set_demo_locale` 写入，AppView 监听后刷新界面与演示数据。
    static DEMO_LOCALE_TX: std::cell::RefCell<Option<async_channel::Sender<Lang>>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) fn demo_visible() -> bool {
    DEMO_VISIBLE.with(std::cell::Cell::get)
}

/// AppView 启动时取走可见性通道；之后每次 [`set_demo_visible`] 变化都会入队。
pub(crate) fn take_visibility_rx() -> async_channel::Receiver<bool> {
    let (tx, rx) = async_channel::unbounded();
    DEMO_VISIBILITY_TX.with(|slot| *slot.borrow_mut() = Some(tx));
    rx
}

/// AppView 启动时取走语言切换通道；之后每次 [`set_demo_locale`] 变化都会入队。
pub(crate) fn take_locale_rx() -> async_channel::Receiver<Lang> {
    let (tx, rx) = async_channel::unbounded();
    DEMO_LOCALE_TX.with(|slot| *slot.borrow_mut() = Some(tx));
    rx
}

fn parse_locale(value: &str) -> Lang {
    if value.trim().to_ascii_lowercase().starts_with("zh") {
        Lang::ZhCn
    } else {
        Lang::En
    }
}

fn query_locale(query: &str) -> Option<Lang> {
    for pair in query.trim_start_matches('?').split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if key.eq_ignore_ascii_case("lang") && !value.is_empty() {
            return Some(parse_locale(&percent_decode(value)));
        }
    }
    None
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            };
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn publish_locale(lang: Lang) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let value = match lang {
        Lang::En => "en",
        Lang::ZhCn => "zh",
    };
    let _ = js_sys::Reflect::set(
        window.as_ref(),
        &wasm_bindgen::JsValue::from_str("__fullfoldDemoLocale"),
        &wasm_bindgen::JsValue::from_str(value),
    );
}

/// 官网父页面 `postMessage({ type: 'fullfold:set-locale', locale })` 的无刷新入口。
///
/// 锁定界面语言并把语言变化送进 AppView 队列：界面立即重绘，演示库数据在
/// 下一次查询时按新语言惰性重建，当前页面、选中文章与滚动位置保持不变。
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn set_demo_locale(locale: &str) {
    let lang = parse_locale(locale);
    crate::i18n::set_lang(lang);
    publish_locale(lang);
}

/// 界面语言变化通知（官网消息与设置页手动切换共用）：推送一次 AppView 刷新。
pub(crate) fn notify_locale_changed(lang: Lang) {
    publish_locale(lang);
    DEMO_LOCALE_TX.with(|slot| {
        if let Some(tx) = slot.borrow().as_ref() {
            let _ = tx.try_send(lang);
        }
    });
}

/// 在 AppView 上挂载语言切换监听（`open_window` 创建视图时调用一次）。
pub(crate) fn install_locale_bridge(
    window: &mut Window,
    cx: &mut Context<AppView>,
) {
    let rx = take_locale_rx();
    cx.spawn_in(
        window,
        async move |this: WeakEntity<AppView>, cx: &mut AsyncWindowContext| {
            while let Ok(lang) = rx.recv().await {
                let alive = this
                    .update_in(cx, |app, window, cx| {
                        apply_demo_locale(app, lang, window, cx);
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        },
    )
    .detach();
}

/// 语言无刷新切换：更新输入框占位文案后同步重拉计数、标签、文件夹、列表、
/// 选中项与当前剪藏正文，并保留阅读位置。
fn apply_demo_locale(
    app: &mut AppView,
    lang: Lang,
    window: &mut Window,
    cx: &mut Context<AppView>,
) {
    app.settings.language = match lang {
        Lang::En => "en".to_string(),
        Lang::ZhCn => "zh-CN".to_string(),
    };
    app.navigation.search.update(cx, |state, cx| {
        state.set_placeholder(
            crate::i18n::t("搜索标题、备注、标签、文件名…"),
            window,
            cx,
        );
    });
    app.window_controls.shortcut_search.update(cx, |state, cx| {
        state.set_placeholder(crate::i18n::t("搜索操作或按键…"), window, cx);
    });
    if let Some(panel) = &app.navigation.search_panel {
        panel.input.update(cx, |state, cx| {
            state.set_placeholder(crate::i18n::t("搜索..."), window, cx);
        });
    }

    let saved_scroll = app.clip_reader.as_ref().and_then(|c| c.last_scroll_top);
    let clip_id = app.clip_reader.as_ref().map(|c| c.id.clone());
    let reader_id = app.reader.as_ref().map(|r| r.id.clone());
    // 演示库名称（侧栏底部）缓存在 AppView::lib：按新语言重取一次。
    if let Ok(guard) = app.bg.shared_backend.lock()
        && let Some(backend) = guard.as_ref()
    {
        app.lib = Some(backend.info());
    }
    app.article_meta.clear();
    app.article_meta_pending.clear();
    app.refresh_stats();
    app.request_query(false);
    if !app.collection.selection.is_empty() {
        app.load_selection();
    }
    if let Some(id) = clip_id {
        app.bg.send(Job::ArticleFull(id));
    }
    if let Some(id) = reader_id {
        app.bg.send(Job::ArticleDoc(id));
    }
    // wasm 下 Job 同步执行、消息在通道里；连泵两次把派生任务（如已读补丁）一并落屏。
    app.pump_bg(window, cx);
    app.pump_bg(window, cx);
    if let Some(rd) = app.reader.as_mut()
        && let Some(item) = app.collection.items.iter().find(|i| i.id == rd.id)
    {
        rd.title = item.title.clone();
    }
    if let (Some(top), Some(tv)) = (
        saved_scroll,
        app.clip_reader.as_ref().and_then(|c| c.tv_state.clone()),
    ) {
        tv.read(cx)
            .list_state()
            .clone()
            .scroll_to(gpui_kit::ListOffset {
                item_ix: top,
                offset_in_item: px(0.),
            });
    }
    cx.notify();
}

/// 官网首屏 iframe 离屏休眠信号（`fullfold-demo-visibility`）。
///
/// `crates/web/index.html` 只转发同源 message；单独打开演示页时不会调用。
/// 离屏时 AppView 暂停动画帧回路与新缩略图加载，回屏立即恢复并补一帧。
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn set_demo_visible(visible: bool) {
    DEMO_VISIBLE.with(|state| state.set(visible));
    DEMO_VISIBILITY_TX.with(|slot| {
        if let Some(tx) = slot.borrow().as_ref() {
            let _ = tx.try_send(visible);
        }
    });
    // 诊断/真浏览器验收：宿主页可直接读当前休眠状态，无需解析内部帧回路。
    if let Some(window) = web_sys::window() {
        let _ = js_sys::Reflect::set(
            window.as_ref(),
            &wasm_bindgen::JsValue::from_str("__fullfoldDemoVisible"),
            &wasm_bindgen::JsValue::from_bool(visible),
        );
    }
}

/// 网页演示的完整启动流程。
pub fn start() {
    gpui_kit::platform::web_init();
    wasm_bindgen_futures::spawn_local(async move {
        let base = page_base();
        crate::web_demo::set_page_base(base.clone());
        let query = web_sys::window()
            .and_then(|w| w.location().search().ok())
            .unwrap_or_default();
        crate::web_scene::set(crate::web_scene::parse(&query));
        // 首帧前锁定界面语言：官网 iframe 的 `?lang=en|zh` 优先，否则按浏览器语言探测。
        let initial_lang = match query_locale(&query) {
            Some(lang) => {
                crate::i18n::set_lang(lang);
                lang
            }
            None => crate::i18n::apply_pref(&crate::settings::load().language),
        };
        publish_locale(initial_lang);
        crate::web_scene::set_layout_probe(query.contains("layoutProbe=1"));

        let mut fonts: Vec<Vec<u8>> = Vec::with_capacity(FONTS.len());
        for name in FONTS {
            match fetch_bytes(&format!("{base}fonts/{name}")).await {
                Ok(bytes) => fonts.push(bytes),
                Err(error) => console_warn(&error),
            }
        }
        if fonts.is_empty() {
            console_warn(crate::i18n::t("字体全部加载失败：界面文字会退化为方框"));
        }

        // 外置精选演示库：构建脚本按需生成 `demo-assets/showcase/manifest.json`
        //（无外置库时写 `mode=builtin` 标记）。缺文件或标记为内置样本时静默回退
        // 内置 24 图样本，wasm 体积不受影响。
        match fetch_bytes(&format!("{base}demo-assets/showcase/manifest.json")).await {
            Ok(bytes) => {
                if let Err(error) = crate::web_demo::showcase::install(&bytes) {
                    console_warn(&error);
                }
            }
            Err(_) => {}
        }

        let platform = WebPlatform::new_with_backend_and_font_fallback(
            false,
            WebBackendPreference::Auto,
            // 中文等 CJK 字形不在随包字体里，交给浏览器 Canvas 文本绘制。
            CanvasFontFallback::EmojiAndCjk,
        );
        let http = Arc::new(platform.fetch_http_client());
        let assets_endpoint = base.trim_end_matches('/').to_string();
        let app = gpui_kit::Application::with_platform(Rc::new(platform))
            .with_http_client(http)
            .with_assets(gpui_kit::assets::Assets::new(assets_endpoint));

        app.run(move |cx| {
            let fonts: Vec<Cow<'static, [u8]>> = fonts.into_iter().map(Cow::Owned).collect();
            let _ = cx.text_system().add_fonts(fonts);
            // 先落地具体字体族：gpui-kit 1.0 的 Theme 初始化会探测平台默认等宽字体
            // （Linux/Web 默认 DejaVu Sans Mono），随包字体里没有时会在首帧 panic。
            let mut theme = gpui_kit::component::Theme::default();
            theme.font_family = "Inter".into();
            theme.mono_font_family = "JetBrains Mono".into();
            cx.set_global(theme);
            gpui_kit::init(cx);
            crate::math::load_fonts(cx);
            crate::apply_theme(crate::ThemePref::Light, cx);
            gpui_kit::component::Theme::update(cx, |theme| {
                theme.mono_font_family = "JetBrains Mono".into();
            });

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(0.), px(0.)),
                    size: size(px(1360.), px(860.)),
                })),
                titlebar: Some(TitlebarOptions {
                    title: Some(crate::i18n::t("Fullfold 在线演示").into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                // 画布整体允许透明：侧栏区域露出宿主页的毛玻璃背板，
                // 主内容区与检查器仍由应用画满实色。
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            };
            let opened = gpui_kit::open_window(options, cx, |window, cx| {
                let view = cx.new(|cx| AppView::new(window, cx));
                view.update(cx, |app, cx| {
                    // 演示库只读：不写设置、不走自动更新、不连本地桥。
                    app.is_fake = true;
                    app.bg.send(Job::SetFake);
                    install_locale_bridge(window, cx);
                });
                view
            });
            cx.spawn(async move |_| {
                if let Err(error) = opened.await {
                    console_warn(&crate::i18n::tf(
                        "无法打开窗口：{error}",
                        &[("error", error.to_string())],
                    ));
                }
            })
            .detach();
        });
    });
}
