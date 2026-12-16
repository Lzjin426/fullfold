//! 网页演示内置资料库：24 张 Unsplash 精选摄影 + 4 篇示范剪藏文章，全部驻留内存，刷新即复位。
//!
//! 外置精选素材库（`demo-assets/showcase/manifest.json`）优先；界面文案与
//! 演示库内容都跟随当前 [`crate::i18n::lang()`]：切换语言时惰性重建内存数据，
//! 保留同一批 ID 与静态资源，不重载 Wasm。
//!
//! 资源以 `demo-assets/<相对路径>` 的伪路径标识，`asset_url` 在运行时把它们
//! 映射到静态演示包里的同源 URL（`img()` 在 wasm 下经 [`asset_img`] 走这层映射）。
//! 图库读写、按色筛选、标签/文件夹整理与划词批注全部由本文件的内存实现完成，
//! 界面层调用的是与桌面版完全同一个 `Backend` trait。

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use web_time::{SystemTime, UNIX_EPOCH};

use crate::api::*;
use crate::i18n::Lang;

/// 演示素材在静态包里的相对目录前缀。
const PREFIX: &str = "demo-assets/";

// ------------------------------------------------------------------ 网络映射

thread_local! {
    /// 页面所在目录的绝对 URL（以 `/` 结尾），由网页入口在启动时写入。
    static PAGE_BASE: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub(crate) fn set_page_base(base: String) {
    PAGE_BASE.with(|b| *b.borrow_mut() = Some(base));
}

/// 伪路径 → 同源绝对 URL；不是演示素材路径时返回 `None`。
pub(crate) fn asset_url(path: &Path) -> Option<String> {
    let raw = path.to_string_lossy();
    let rel = raw.strip_prefix(PREFIX)?;
    PAGE_BASE.with(|b| {
        let base = b.borrow();
        let base = base.as_deref()?;
        Some(format!("{base}{PREFIX}{rel}"))
    })
}

/// 用 fetch 取一组字节（字体、图片），失败带 URL 上下文。
#[cfg(target_family = "wasm")]
pub(crate) async fn fetch_bytes(url: &str) -> std::result::Result<Vec<u8>, String> {
    use wasm_bindgen::JsCast as _;
    let window = web_sys::window().ok_or("没有 window")?;
    let value = wasm_bindgen_futures::JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(|e| format!("{url}: {e:?}"))?;
    let response: web_sys::Response = value
        .dyn_into()
        .map_err(|_| format!("{url}: 不是 Response"))?;
    if !response.ok() {
        return Err(format!("{url}: HTTP {}", response.status()));
    }
    let buffer = wasm_bindgen_futures::JsFuture::from(
        response
            .array_buffer()
            .map_err(|e| format!("{url}: {e:?}"))?,
    )
    .await
    .map_err(|e| format!("{url}: {e:?}"))?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

/// 在浏览器新标签页打开链接；被拦截时返回 false。
#[cfg(target_family = "wasm")]
pub(crate) fn open_url(url: &str) -> bool {
    web_sys::window()
        .and_then(|w| w.open_with_url_and_target(url, "_blank").ok())
        .is_some()
}

// ------------------------------------------------------------------ 数据

struct DemoFolder {
    folder: Folder,
    scope: ScopeFilter,
}

struct DemoData {
    items: Vec<Item>,
    folders: Vec<DemoFolder>,
    /// 文章 Markdown 正文（与 `ArticleDoc.text` 同源）。
    markdown: HashMap<ItemId, String>,
    /// 外置精选素材库的图片伪路径（`demo-assets/…`）；内置样本走 `IMAGES`。
    asset_files: HashMap<ItemId, PathBuf>,
    /// 外置素材库的 360px 列表缩略图伪路径；列表只解码小图，原图留给快看/详情。
    thumb_files: HashMap<ItemId, PathBuf>,
    /// 已本地化的离线快照伪路径；网页端没有内嵌 WebView 时退回浏览器新标签页。
    snapshots: HashMap<ItemId, PathBuf>,
    extra_tags: [Vec<String>; 2],
    next_folder: u64,
    /// 这份内存数据对应的界面语言；与 `i18n::lang()` 不一致时惰性重建。
    lang: Lang,
}

enum DemoSource {
    Builtin {
        base: String,
        now: i64,
    },
    Showcase {
        manifest: Arc<showcase::Manifest>,
        base: String,
        now: i64,
    },
}

impl DemoSource {
    fn build(&self, lang: Lang) -> DemoData {
        match self {
            DemoSource::Builtin { base, now } => builtin::build_data(*now, base, lang),
            DemoSource::Showcase {
                manifest,
                base,
                now,
            } => showcase::build_data(manifest, base, *now, lang),
        }
    }

    fn library_name(&self, lang: Lang) -> String {
        match self {
            DemoSource::Builtin { .. } => {
                pick(lang, "Fullfold 演示图库", "Fullfold Demo Gallery").to_string()
            }
            DemoSource::Showcase { .. } => pick(
                lang,
                "Fullfold 官方演示库",
                "Fullfold Official Demo Library",
            )
            .to_string(),
        }
    }
}

pub struct DemoBackend {
    source: DemoSource,
    data: Mutex<DemoData>,
    /// 单测用的显式语言覆盖（0=跟随全局、1=中文、2=英文）。
    locale_override: AtomicU8,
}

/// 按显式语言选择中文或英文文案。
pub(super) fn pick(lang: Lang, zh: &'static str, en: &'static str) -> &'static str {
    match lang {
        Lang::ZhCn => zh,
        Lang::En => en,
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(1_760_000_000_000)
}

fn asset(rel: &str) -> PathBuf {
    PathBuf::from(format!("{PREFIX}{rel}"))
}

fn color_near(a: &str, b: &str) -> bool {
    fn parse(s: &str) -> Option<(i32, i32, i32)> {
        let h = s.trim_start_matches('#');
        if h.len() != 6 {
            return None;
        }
        Some((
            i32::from_str_radix(&h[0..2], 16).ok()?,
            i32::from_str_radix(&h[2..4], 16).ok()?,
            i32::from_str_radix(&h[4..6], 16).ok()?,
        ))
    }
    match (parse(a), parse(b)) {
        (Some(a), Some(b)) => {
            let d2 = (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2) + (a.2 - b.2).pow(2);
            // 与核心库 `COLOR_MATCH_DISTANCE_SQ`（88²）一致。
            d2 <= 88 * 88
        }
        _ => false,
    }
}

impl DemoBackend {
    pub fn new() -> Self {
        let base = PAGE_BASE
            .with(|b| b.borrow().clone())
            .unwrap_or_else(|| "/".to_string());
        let now = now_ms();
        // 外置精选素材库优先：构建脚本把 63 图与精选剪藏转成静态资源与清单，
        // wasm 只在运行时按需加载；没有清单或清单标记为内置样本时回退内置样本。
        let source = match showcase::take() {
            Some(manifest) => DemoSource::Showcase {
                manifest,
                base,
                now,
            },
            None => DemoSource::Builtin { base, now },
        };
        let lang = crate::i18n::lang();
        let data = source.build(lang);
        Self {
            source,
            data: Mutex::new(data),
            locale_override: AtomicU8::new(0),
        }
    }

    /// 以指定语言构建（单测用，不依赖全局语言状态）。
    #[cfg(test)]
    pub(crate) fn new_with_lang(lang: Lang) -> Self {
        let this = Self::new();
        this.set_locale_for_test(lang);
        this
    }

    /// 单测模拟运行时语言切换：下一次查询按新语言重建内存数据。
    #[cfg(test)]
    pub(crate) fn set_locale_for_test(&self, lang: Lang) {
        let code = match lang {
            Lang::ZhCn => 1,
            Lang::En => 2,
        };
        self.locale_override.store(code, Ordering::Relaxed);
    }

    fn active_lang(&self) -> Lang {
        match self.locale_override.load(Ordering::Relaxed) {
            1 => Lang::ZhCn,
            2 => Lang::En,
            _ => crate::i18n::lang(),
        }
    }

    /// 取当前语言下的数据；界面语言切换后首次访问时按新语言重建。
    /// 重建期间不访问文件系统，只复用已加载清单与静态资源映射。
    fn lock_data(&self) -> std::sync::MutexGuard<'_, DemoData> {
        let mut guard = self.data.lock().unwrap();
        let lang = self.active_lang();
        if guard.lang != lang {
            *guard = self.source.build(lang);
        }
        guard
    }

    fn info(&self) -> LibraryInfo {
        LibraryInfo {
            root: PathBuf::from("demo://fullfold-example-library"),
            id: "lib_web_demo".to_string(),
            name: self.source.library_name(self.active_lang()),
        }
    }
}

mod backend;
mod builtin;
mod builtin_en;
pub(crate) mod showcase;
#[cfg(test)]
mod tests;

pub(crate) use showcase::is_demo_asset_url;

/// 是否为网页演示虚拟素材路径（`demo-assets/…` 伪路径或 http(s) 远程 URL）：
/// 这些路径在本地磁盘上没有对应文件，不能拿去做文件头嗅探。
pub(crate) fn is_demo_asset_path(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    raw.starts_with(PREFIX)
        || raw.starts_with("demo-assets\\")
        || raw.starts_with("http://")
        || raw.starts_with("https://")
}
