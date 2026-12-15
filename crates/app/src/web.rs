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
use crate::bg::Job;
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
        // 首帧前按浏览器语言锁定界面语言（auto 探测 navigator.language）。
        crate::i18n::apply_pref(&crate::settings::load().language);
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
                view.update(cx, |app, _cx| {
                    // 演示库只读：不写设置、不走自动更新、不连本地桥。
                    app.is_fake = true;
                    app.bg.send(Job::SetFake);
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
