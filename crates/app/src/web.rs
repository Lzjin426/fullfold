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

        let mut fonts: Vec<Vec<u8>> = Vec::with_capacity(FONTS.len());
        for name in FONTS {
            match fetch_bytes(&format!("{base}fonts/{name}")).await {
                Ok(bytes) => fonts.push(bytes),
                Err(error) => console_warn(&error),
            }
        }
        if fonts.is_empty() {
            console_warn("字体全部加载失败：界面文字会退化为方框");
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
                    title: Some("Fullfold 在线演示".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                window_background: WindowBackgroundAppearance::Opaque,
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
            if let Err(error) = opened {
                console_warn(&format!("无法打开窗口：{error}"));
            }
        });
    });
}
