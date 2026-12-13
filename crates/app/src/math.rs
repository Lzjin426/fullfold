//! 正文公式排版：katex-rs 生成 KaTeX 的 HTML，一个 katex.css 0.16 的小型模拟层
//! 把这棵树排成 GPUI 可绘制的项（KaTeX 字体里的字形、边框画出的分数线、KaTeX 的
//! SVG 路径），再交给 GPUI 绘制。
//!
//! 移植自 Quiet（MIT）的 `src/editor/math.rs`，字体随 `assets/fonts/katex`（KaTeX，
//! MIT）打包，许可见同目录 LICENSE。与 Quiet 的差异：
//! - 字号跟随阅读器正文：行内取行内上下文，块级取窗口文本样式；
//! - 颜色取当前主题前景色，公式自带的 `\color{}` 在深色下抬亮到可读；
//! - 块级公式按正文宽度居中，`\tag` 右对齐，过宽时等比缩小重排；
//! - 接入 `gpui-base` 的 Markdown 扩展点：行内 `$…$` 是原子行内元素，块级 `$$…$$`
//!   与独占一段的 `\begin{align}` 等环境是自定义块；KaTeX 解析失败时回退原始文本。

use gpui_kit::component::text::{
    InlineElement, InlineRenderContext, MarkdownExtensions, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin, markdown_ast,
};
use gpui_kit::*;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// 行内公式的扩展名（`MarkdownNode::name`）。
pub const INLINE_NAME: &str = "fullfold-math-inline";
/// 块级公式的扩展名。
pub const BLOCK_NAME: &str = "fullfold-math-block";

/// KaTeX 字体（MIT），编译进二进制，避免运行时找字体。
pub const FONTS: &[(&str, &[u8])] = &[
    ("KaTeX_AMS-Regular.ttf", include_bytes!("../assets/fonts/katex/KaTeX_AMS-Regular.ttf")),
    ("KaTeX_Caligraphic-Bold.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Caligraphic-Bold.ttf")),
    ("KaTeX_Caligraphic-Regular.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Caligraphic-Regular.ttf")),
    ("KaTeX_Fraktur-Bold.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Fraktur-Bold.ttf")),
    ("KaTeX_Fraktur-Regular.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Fraktur-Regular.ttf")),
    ("KaTeX_Main-Bold.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Main-Bold.ttf")),
    ("KaTeX_Main-BoldItalic.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Main-BoldItalic.ttf")),
    ("KaTeX_Main-Italic.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Main-Italic.ttf")),
    ("KaTeX_Main-Regular.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Main-Regular.ttf")),
    ("KaTeX_Math-BoldItalic.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Math-BoldItalic.ttf")),
    ("KaTeX_Math-Italic.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Math-Italic.ttf")),
    ("KaTeX_SansSerif-Bold.ttf", include_bytes!("../assets/fonts/katex/KaTeX_SansSerif-Bold.ttf")),
    ("KaTeX_SansSerif-Italic.ttf", include_bytes!("../assets/fonts/katex/KaTeX_SansSerif-Italic.ttf")),
    ("KaTeX_SansSerif-Regular.ttf", include_bytes!("../assets/fonts/katex/KaTeX_SansSerif-Regular.ttf")),
    ("KaTeX_Script-Regular.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Script-Regular.ttf")),
    ("KaTeX_Size1-Regular.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Size1-Regular.ttf")),
    ("KaTeX_Size2-Regular.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Size2-Regular.ttf")),
    ("KaTeX_Size3-Regular.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Size3-Regular.ttf")),
    ("KaTeX_Size4-Regular.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Size4-Regular.ttf")),
    ("KaTeX_Typewriter-Regular.ttf", include_bytes!("../assets/fonts/katex/KaTeX_Typewriter-Regular.ttf")),
];

/// 注册 KaTeX 字体；重复调用只生效一次。
pub fn load_fonts(cx: &App) {
    static LOADED: std::sync::Once = std::sync::Once::new();
    LOADED.call_once(|| {
        let fonts: Vec<Cow<'static, [u8]>> =
            FONTS.iter().map(|(_, bytes)| Cow::Borrowed(*bytes)).collect();
        let _ = cx.text_system().add_fonts(fonts);
    });
}

/// `.katex { font-size: 18px }`：Quiet 的固定字号，测试与回退用。
pub const FONT_PX: f32 = 18.;

/// Asset path prefix for the SVG pieces generated during layout.
pub const SVG_PREFIX: &str = "katex-svg/";

const SIZES: [f32; 11] = [0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.2, 1.44, 1.728, 2.074, 2.488];

/// The test for rendering as a block (display) equation: multi-line `$$`
/// imports, or `/\\begin\n*\{(equation|split|align|gather|alignat|CD)\}|\\tag/`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn is_block(src: &str) -> bool {
    if src.contains('\n') || src.contains("\\tag") {
        return true;
    }
    let mut rest = src;
    while let Some(i) = rest.find("\\begin") {
        let after = rest[i + 6..].trim_start_matches('\n');
        if let Some(body) = after.strip_prefix('{') {
            for env in ["equation", "split", "align", "gather", "alignat", "CD"] {
                if body.strip_prefix(env).is_some_and(|r| r.starts_with('}')) {
                    return true;
                }
            }
        }
        rest = &rest[i + 6..];
    }
    false
}

/// SVG 片段在 GPUI 精灵图集里的键：同一份标记得到同一个键。
fn svg_key(markup: &str) -> SharedString {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    markup.hash(&mut h);
    format!("{SVG_PREFIX}{:016x}.svg", h.finish()).into()
}

#[derive(Clone)]
enum Item {
    Text { x: f32, y: f32, line: ShapedLine },
    Rect { x: f32, y: f32, w: f32, h: f32, color: Hsla },
    Svg { x: f32, y: f32, w: f32, h: f32, key: SharedString, data: Rc<Vec<u8>>, color: Hsla },
}

impl Item {
    fn shift(&mut self, dx: f32, dy: f32) {
        match self {
            Item::Text { x, y, .. } | Item::Rect { x, y, .. } | Item::Svg { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
        }
    }
}

/// A laid-out equation. Coordinates are px with the origin at the left end
/// of the first line's baseline.
pub struct Math {
    pub width: f32,
    pub ascent: f32,
    pub depth: f32,
    items: Vec<Item>,
    /// `\tag{..}` of a display equation, right-aligned in the row.
    pub tag: Option<Box<Math>>,
}

mod paint;

/// `[at, at + len)` in px moved onto device pixels (`scale` of them to a px): its edges rounded to
/// the nearest, at least one pixel long, as browsers lay borders.
fn on_pixels(at: f32, len: f32, scale: f32) -> (f32, f32) {
    let a = (at * scale).round();
    let b = ((at + len) * scale).round().max(a + 1.);
    (a / scale, b / scale)
}

type Key = (String, bool, u32, u32, u32);

thread_local! {
    static CTX: katex::KatexContext = katex::KatexContext::default();
    static CACHE: RefCell<HashMap<Key, Option<Rc<Math>>>> = RefCell::new(HashMap::new());
    /// 当前这次排版是深色页面（由正文前景色判断），供 `\color{..}` 抬亮使用。
    static DARK_PAGE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Lay out `src` at `font_px`; `None` when KaTeX rejects it (无效公式).
/// Equation numbers count up from `eqno + 1` (`counter-reset: katexEqnNo eqno`).
pub fn layout(src: &str, display: bool, font_px: f32, color: Hsla, eqno: u32, window: &Window) -> Option<Rc<Math>> {
    DARK_PAGE.with(|d| d.set(color.l > 0.55));
    let key = (src.to_string(), display, font_px.to_bits(), u32::from(Rgba::from(color)), eqno);
    if let Some(hit) = CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return hit;
    }
    let math = render_html(src, display).and_then(|html| {
        let root = parse(&html)?;
        let mut eng = Engine { ts: window.text_system(), eqno };
        Some(Rc::new(eng.root(&root, display, font_px, color)))
    });
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 2000 {
            c.clear();
        }
        c.insert(key, math.clone());
    });
    math
}

fn render_html(src: &str, display: bool) -> Option<String> {
    let mut settings = katex::types::Settings::default();
    settings.display_mode = display;
    settings.output = katex::types::OutputFormat::Html;
    settings.throw_on_error = true;
    // 恶意超宽公式（\rule{1e9em}…）不应把排版层撑爆；50em 足够正常公式。
    settings.max_size = 50.0;
    // 行内保持 KaTeX 的 textstyle（分式/求和与正文行高自然融合），块级才用
    // displaystyle；display_mode 已交给 KaTeX，不再手工拼命令。
    let expr = if display {
        format!("\\displaystyle {}", src.trim())
    } else {
        src.trim().to_string()
    };
    CTX.with(|ctx| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| katex::core::render_to_string(ctx, &expr, &settings)))
            .ok()?
            .ok()
    })
}

thread_local! {
    static VALID: RefCell<HashMap<String, bool>> = RefCell::new(HashMap::new());
}

/// Whether KaTeX accepts `src` as math. Caption display uses this before
/// laying anything out, so an invalid `$…$` can fall back to its source text.
pub fn valid(src: &str) -> bool {
    if let Some(hit) = VALID.with(|c| c.borrow().get(src).copied()) { return hit }
    let ok = render_html(src, false).is_some();
    VALID.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 2000 { c.clear(); }
        c.insert(src.to_string(), ok);
    });
    ok
}

// ------------------------------------------------------ TextView 公式扩展

/// 一个公式节点的解析结果：TeX 源、display 模式、以及复制/回退用的原文。
#[derive(Clone)]
struct MathSource {
    tex: String,
    display: bool,
    raw: String,
}

/// 行内 `$…$`：识别规则保守（价格、空串、首尾空白、闭合 `$` 紧跟数字都不接管），
/// 再交给 KaTeX 判定语法；KaTeX 不认的 `$…$` 返回 `None`，TextView 会把它还原成
/// 普通 Markdown 文本。
struct InlineMathPlugin;

impl MarkdownPlugin for InlineMathPlugin {
    fn name(&self) -> &str {
        INLINE_NAME
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        if !matches!(node, markdown_ast::Node::InlineMath(_)) {
            return None;
        }
        let source = cx.node_source(node)?;
        let after = node
            .position()
            .and_then(|position| cx.source().as_bytes().get(position.end.offset).copied());
        let tex = inline_tex(source, after)?;
        Some(
            MarkdownNode::new(
                INLINE_NAME,
                MathSource {
                    tex,
                    display: false,
                    raw: source.to_string(),
                },
            )
            .text(source)
            .markdown(source),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        window: &mut Window,
        _cx: &mut App,
    ) -> Option<InlineElement> {
        let source = node.data::<MathSource>()?;
        let font_px = f32::from(context.font_size()).max(6.);
        let color = context.text_style().color;
        let math = layout(&source.tex, source.display, font_px, color, 0, window)?;
        let (ascent, depth) = math.ink_bounds();
        let (width, height) = (math.width, ascent + depth);
        let element = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                math.paint(point(bounds.origin.x, bounds.origin.y + px(ascent)), window, cx);
            },
        )
        .w(px(width))
        .h(px(height));
        Some(InlineElement::new(element).with_baseline(px(ascent)))
    }
}

/// 行内公式的 TeX（去掉两侧 `$`）；不像公式时返回 `None`。
fn inline_tex(source: &str, after: Option<u8>) -> Option<String> {
    let body = source.strip_prefix('$')?.strip_suffix('$')?;
    if body.is_empty() || body.starts_with('$') || body.contains('\n') {
        return None;
    }
    let first = body.chars().next()?;
    let last = body.chars().last()?;
    // Pandoc 的行内公式规则：开头 `$` 后、结尾 `$` 前都不能是空白；
    // 结尾 `$` 后紧跟数字更像价格（"$5 and $10"）。
    if first.is_whitespace() || last.is_whitespace() || last == '\\' {
        return None;
    }
    if after.is_some_and(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if !looks_like_math(body) {
        return None;
    }
    let tex = body.to_string();
    valid(&tex).then_some(tex)
}

/// 像公式的行内内容：ASCII 字母/希腊字母，或除 `-` 之外的运算符 / 命令。
///
/// 关键防误判：中文（及中文标点）本身是 Unicode 字母，不能拿 `is_alphabetic`
/// 当判据；不含反斜杠命令却含 CJK 的候选（`$5买了$`）直接拒绝；数字开头紧跟
/// 中文的候选（`$5，公式$`）也拒绝。
fn looks_like_math(body: &str) -> bool {
    let has_cjk = body.chars().any(is_cjk);
    if has_cjk && !body.contains('\\') {
        return false;
    }
    let mut chars = body.chars();
    if let Some(first) = chars.next()
        && first.is_ascii_digit()
        && chars.next().is_some_and(is_cjk)
    {
        return false;
    }
    let has_letter = body.chars().any(|c| {
        c.is_ascii_alphabetic()
            || matches!(c as u32, 0x370..=0x3FF | 0x1F00..=0x1FFF | 0x2100..=0x214F)
    });
    let has_operator = body.chars().any(|c| {
        matches!(
            c,
            '\\' | '^' | '_' | '{' | '}' | '=' | '+' | '*' | '/' | '<' | '>' | '|' | '&' | '%'
        )
    });
    has_letter || has_operator
}

/// CJK 汉字、假名与中文/全角标点：这些字符出现在公式里只能是 `\text{…}`。
fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x2E80..=0x2FFF   // radicals, Kangxi
        | 0x3000..=0x303F // CJK punctuation
        | 0x3040..=0x30FF // kana
        | 0x3400..=0x4DBF // CJK ext A
        | 0x4E00..=0x9FFF // CJK unified
        | 0xF900..=0xFAFF // compatibility ideographs
        | 0xFF00..=0xFFEF // fullwidth forms, 中文标点
    )
}

/// 独占一个段落的 LaTeX 环境，例如 `\begin{align} … \end{align}`。
/// 只认 KaTeX 支持的数学环境，避免把普通段落误当公式。
fn standalone_environment(source: &str) -> Option<&str> {
    let text = source.trim();
    let rest = text.strip_prefix("\\begin{")?;
    let close = rest.find('}')?;
    let env = &rest[..close];
    if !KATEX_ENVIRONMENTS.contains(&env) {
        return None;
    }
    text.ends_with(&format!("\\end{{{env}}}")).then_some(env)
}

/// KaTeX 支持的块级数学环境（含带星号变体）。
const KATEX_ENVIRONMENTS: &[&str] = &[
    "equation", "equation*", "align", "align*", "aligned", "gather", "gather*", "gathered",
    "split", "alignat", "alignat*", "multline", "multline*", "cases", "dcases", "rcases",
    "matrix", "pmatrix", "bmatrix", "Bmatrix", "vmatrix", "Vmatrix", "smallmatrix", "array",
    "subarray", "CD",
];

/// 独占一段的单行 `$$…$$`。markdown-rs 会把它解析成 `Paragraph([InlineMath])`，
/// 而不是 `Node::Math`，所以块级解析要自己认。
fn standalone_dollar_block(source: &str) -> Option<&str> {
    let text = source.trim();
    let inner = text.strip_prefix("$$")?.strip_suffix("$$")?;
    if inner.trim().is_empty() || inner.contains("$$") {
        return None;
    }
    Some(inner.trim())
}

/// 块级版本的纯判定：`$$…$$`（含单行段落形态）、`Node::Math`（拼接首行 meta）、
/// 以及独占一段的 KaTeX 数学环境。返回值携带 TeX 与原文。
fn claim_block(node: &markdown_ast::Node, source: &str) -> Option<MathSource> {
    let raw = source.to_string();
    let tex = match node {
        markdown_ast::Node::Math(math) => {
            // `$$ a=b\nc=d\n$$` 的 mdast 会把首行放进 meta、其余放进 value。
            let mut tex = String::new();
            if let Some(meta) = math.meta.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
                tex.push_str(meta);
                // 首行是公式的一部分：用换行命令接上，而不是让 KaTeX 把换行当空格。
                tex.push_str("\\\\\n");
            }
            tex.push_str(&math.value);
            tex
        }
        markdown_ast::Node::Paragraph(_) => {
            match standalone_dollar_block(&raw) {
                Some(inner) => inner.to_string(),
                None => {
                    // 不再限制子节点必须是 Text：公式里的 `\\` 行尾空格会变 Break，
                    // `a*b*c` 会变 Emphasis，`<x,y>` 会变 Html，`[a,b](x)` 会变 Link。
                    standalone_environment(&raw)?;
                    raw.trim().to_string()
                }
            }
        }
        _ => return None,
    };
    if tex.trim().is_empty() {
        return None;
    }
    Some(MathSource {
        tex,
        display: true,
        raw,
    })
}

/// 块级 `$$…$$` 与独占一段的公式环境都由这里接管：KaTeX 失败时渲染层回退原文。
fn parse_block(
    node: &markdown_ast::Node,
    cx: &MarkdownParseContext<'_>,
) -> Option<MarkdownNode> {
    let raw = cx.node_source(node)?.to_string();
    let source = claim_block(node, &raw)?;
    Some(
        MarkdownNode::new(BLOCK_NAME, source)
            .text(raw.clone())
            .markdown(raw),
    )
}

/// 块级公式：按正文宽度居中，过宽时等比缩小重排，`\tag` 右对齐；失败回退原文。
fn render_block(node: &MarkdownNode, window: &mut Window, _cx: &mut App) -> AnyElement {
    let Some(source) = node.data::<MathSource>() else {
        return div().child(node.as_text().to_string()).into_any_element();
    };
    let style = window.text_style();
    let font_px = f32::from(style.font_size.to_pixels(window.rem_size())).max(8.);
    let color = style.color;
    let Some(math) = layout(&source.tex, source.display, font_px, color, 0, window) else {
        // KaTeX 不认识：把原始 LaTeX 文本原样留在正文里，绝不白屏。
        return div()
            .w_full()
            .py(px(6.))
            .child(
                div()
                    .text_color(color.opacity(0.72))
                    .child(source.raw.clone()),
            )
            .into_any_element();
    };
    let (ink_ascent, ink_depth) = math.ink_bounds();
    let height = (ink_ascent + ink_depth).max(font_px);
    let tex = source.tex.clone();
    let element = canvas(
        move |bounds, window: &mut Window, _cx: &mut App| {
            let mut math = math;
            let width = f32::from(bounds.size.width);
            // `\tag` 右对齐要占住右侧：缩放时给它和滚动条留出空间。
            let reserve = math.tag.as_ref().map_or(0., |tag| tag.width + 18.);
            let available = (width - reserve).max(1.);
            if width > 1. && math.width > available {
                let scale = (available / math.width).clamp(0.45, 1.);
                if let Some(fit) = layout(&tex, true, font_px * scale, color, 0, window) {
                    math = fit;
                }
            }
            (math, width)
        },
        move |bounds, (math, width), window, cx| {
            let x = bounds.origin.x + px(((width - math.width) / 2.).max(0.));
            let y = bounds.origin.y;
            math.paint(point(x, y + px(math.ascent)), window, cx);
            if let Some(tag) = math.tag.as_deref() {
                // 让开阅读器右侧悬浮滚动条（约 12px），编号不被遮住；
                // 基线与首行公式共用 math.ascent，编号才不会上下漂。
                let tx = bounds.origin.x + px((width - tag.width - 18.).max(0.));
                tag.paint(point(tx, y + px(math.ascent)), window, cx);
            }
        },
    )
    .w_full()
    .h(px(height));
    div()
        .w_full()
        .py(px(8.))
        .child(element)
        .into_any_element()
}

static EXTENSIONS: std::sync::OnceLock<MarkdownExtensions> = std::sync::OnceLock::new();

/// 阅读器用的 Markdown 扩展：行内公式 + 块级公式。只构建一次，避免每帧重解析。
pub fn extensions() -> MarkdownExtensions {
    EXTENSIONS
        .get_or_init(|| {
            MarkdownExtensions::default()
                .plugin(InlineMathPlugin)
                .block_parser(parse_block)
                .block_renderer(BLOCK_NAME, render_block)
        })
        .clone()
}

// ------------------------------------------------------------------ DOM

struct El {
    name: String,
    class: Vec<String>,
    style: Vec<(String, String)>,
    attrs: Vec<(String, String)>,
    kids: Vec<N>,
}

enum N {
    El(El),
    Text(String),
}

impl El {
    fn has(&self, c: &str) -> bool {
        self.class.iter().any(|x| x == c)
    }
    fn any(&self, cs: &[&str]) -> bool {
        cs.iter().any(|c| self.has(c))
    }
    fn style(&self, k: &str) -> Option<&str> {
        self.style.iter().rev().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }
    fn attr(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }
    fn els(&self) -> impl Iterator<Item = &El> {
        self.kids.iter().filter_map(|k| if let N::El(e) = k { Some(e) } else { None })
    }
    fn find(&self, c: &str) -> Option<&El> {
        if self.has(c) {
            return Some(self);
        }
        self.els().find_map(|e| e.find(c))
    }
}

fn parse(html: &str) -> Option<El> {
    use quick_xml::events::{BytesStart, Event};
    let mut reader = quick_xml::Reader::from_str(html);
    reader.config_mut().trim_text(false);
    let new_el = |e: &BytesStart| -> El {
        let mut el = El {
            name: String::from_utf8_lossy(e.name().as_ref()).into_owned(),
            class: vec![],
            style: vec![],
            attrs: vec![],
            kids: vec![],
        };
        for a in e.attributes().flatten() {
            let k = String::from_utf8_lossy(a.key.as_ref()).into_owned();
            let v = a.unescape_value().map(|v| v.into_owned()).unwrap_or_default();
            match k.as_str() {
                // katex-rs prefixes generic class names (`katex-base`, ...).
                "class" => {
                    el.class = v
                        .split_whitespace()
                        .map(|c| match c.strip_prefix("katex-") {
                            Some(r) if !matches!(r, "html" | "display" | "mathml" | "version") => r.to_string(),
                            _ => c.to_string(),
                        })
                        .collect()
                }
                "style" => {
                    el.style = v
                        .split(';')
                        .filter_map(|d| d.split_once(':'))
                        .map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))
                        .collect()
                }
                _ => el.attrs.push((k, v)),
            }
        }
        el
    };
    let mut stack = vec![El { name: "#root".into(), class: vec![], style: vec![], attrs: vec![], kids: vec![] }];
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => stack.push(new_el(&e)),
            Event::Empty(e) => {
                let el = new_el(&e);
                stack.last_mut()?.kids.push(N::El(el));
            }
            Event::End(_) => {
                let el = stack.pop()?;
                stack.last_mut()?.kids.push(N::El(el));
            }
            Event::Text(t) => {
                let s = t.unescape().ok()?.into_owned();
                stack.last_mut()?.kids.push(N::Text(s));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if stack.len() != 1 {
        return None;
    }
    stack.pop()
}

// --------------------------------------------------------------- layout

#[derive(Default)]
struct Bx {
    /// Outer (margin-box) width.
    w: f32,
    /// Extent above / below the baseline.
    h: f32,
    d: f32,
    items: Vec<Item>,
    /// Creates a line box in its container (text or an atomic inline).
    lines: bool,
    /// Depends on the containing block width (`width: 100%`).
    pct: bool,
}

impl Bx {
    fn append(&mut self, mut b: Bx) {
        for it in &mut b.items {
            it.shift(self.w, 0.);
        }
        self.items.append(&mut b.items);
        self.w += b.w;
        self.h = self.h.max(b.h);
        self.d = self.d.max(b.d);
        self.lines |= b.lines;
        self.pct |= b.pct;
    }
}

#[derive(Clone)]
struct Ctx {
    fs: f32,
    family: &'static str,
    bold: bool,
    italic: bool,
    color: Hsla,
    /// Inherited text-align: 0 left, .5 center, 1 right.
    align: f32,
    /// Containing block width, once known.
    cb: Option<f32>,
}

/// (classes, family, bold, italic) in katex.css order.
const FONT_RULES: &[(&[&str], Option<&str>, Option<bool>, Option<bool>)] = &[
    (&["textbf"], None, Some(true), None),
    (&["textit"], None, None, Some(true)),
    (&["textrm"], Some("KaTeX_Main"), None, None),
    (&["textsf"], Some("KaTeX_SansSerif"), None, None),
    (&["texttt"], Some("KaTeX_Typewriter"), None, None),
    (&["mathnormal"], Some("KaTeX_Math"), None, Some(true)),
    (&["mathit"], Some("KaTeX_Main"), None, Some(true)),
    (&["mathrm"], None, None, Some(false)),
    (&["mathbf"], Some("KaTeX_Main"), Some(true), None),
    (&["boldsymbol"], Some("KaTeX_Math"), Some(true), Some(true)),
    (&["amsrm", "mathbb", "textbb"], Some("KaTeX_AMS"), None, None),
    (&["mathcal"], Some("KaTeX_Caligraphic"), None, None),
    (&["mathfrak", "textfrak"], Some("KaTeX_Fraktur"), None, None),
    (&["mathboldfrak", "textboldfrak"], Some("KaTeX_Fraktur"), Some(true), None),
    (&["mathtt"], Some("KaTeX_Typewriter"), None, None),
    (&["mathscr", "textscr"], Some("KaTeX_Script"), None, None),
    (&["mathsf", "textsf"], Some("KaTeX_SansSerif"), None, None),
    (&["mathboldsf", "textboldsf"], Some("KaTeX_SansSerif"), Some(true), None),
    (&["mathsfit", "mathitsf", "textitsf"], Some("KaTeX_SansSerif"), None, Some(true)),
    (&["mainrm"], Some("KaTeX_Main"), None, Some(false)),
];

const INLINE_BLOCK: &[&str] = &[
    "base",
    "strut",
    "mspace",
    "nulldelimiter",
    "frac-line",
    "rule",
    "overline-line",
    "underline-line",
    "hline",
    "hdashline",
    "fix",
    "vertical-separator",
    "arraycolsep",
    "cd-vert-arrow",
    "overlay",
    "stretchy",
    "vbox",
    "hbox",
    "thinbox",
];

const FULL_WIDTH: &[&str] =
    &["frac-line", "overline-line", "underline-line", "hline", "hdashline", "stretchy", "hide-tail", "hbox"];

const ABS: &[&str] = &["halfarrow-left", "halfarrow-right", "brace-left", "brace-center", "brace-right"];

fn len(v: &str, fs: f32, cb: Option<f32>) -> Option<f32> {
    let v = v.trim();
    if let Some(n) = v.strip_suffix("em") {
        n.parse::<f32>().ok().map(|n| n * fs)
    } else if let Some(n) = v.strip_suffix("px") {
        n.parse().ok()
    } else if let Some(n) = v.strip_suffix('%') {
        Some(n.parse::<f32>().ok()? / 100. * cb?)
    } else {
        v.parse().ok()
    }
}

/// Expand a 1–4 value box shorthand into [top, right, bottom, left].
fn sides(v: &str) -> [&str; 4] {
    let p: Vec<&str> = v.split_whitespace().collect();
    match p.len() {
        1 => [p[0]; 4],
        2 => [p[0], p[1], p[0], p[1]],
        3 => [p[0], p[1], p[2], p[1]],
        4 => [p[0], p[1], p[2], p[3]],
        _ => ["0"; 4],
    }
}

/// Chrome rounds border widths down to whole device pixels (min 1).
fn snap(w: f32) -> f32 {
    if w <= 0. { 0. } else { (w * 2.).floor().max(1.) / 2. }
}

fn css_color(v: &str) -> Option<Hsla> {
    let v = v.trim();
    if let Some(h) = v.strip_prefix('#') {
        let n = u32::from_str_radix(h, 16).ok()?;
        let rgb = match h.len() {
            3 => ((n >> 8 & 0xf) * 0x11) << 16 | ((n >> 4 & 0xf) * 0x11) << 8 | ((n & 0xf) * 0x11),
            6 => n,
            _ => return None,
        };
        return Some(rgb_u32(rgb));
    }
    let rgb = match v.to_ascii_lowercase().as_str() {
        "black" => 0x000000,
        "white" => 0xffffff,
        "red" => 0xff0000,
        "green" => 0x008000,
        "blue" => 0x0000ff,
        "yellow" => 0xffff00,
        "cyan" | "aqua" => 0x00ffff,
        "magenta" | "fuchsia" => 0xff00ff,
        "gray" | "grey" => 0x808080,
        "orange" => 0xffa500,
        "purple" => 0x800080,
        "brown" => 0xa52a2a,
        "pink" => 0xffc0cb,
        "lime" => 0x00ff00,
        "navy" => 0x000080,
        "teal" => 0x008080,
        "olive" => 0x808000,
        "maroon" => 0x800000,
        "silver" => 0xc0c0c0,
        "gold" => 0xffd700,
        "violet" => 0xee82ee,
        _ => return None,
    };
    Some(rgb_u32(rgb))
}

/// 公式自带的颜色（`\color{navy}`）写在浅色页面的假设上：深色页面里把它抬亮到可读
/// （黑色会直接消失）。
fn rgb_u32(n: u32) -> Hsla {
    let mut c: Hsla = rgb(n).into();
    if DARK_PAGE.with(|d| d.get()) && c.l < 0.72 {
        c.l = 0.72 + c.l * 0.18;
        c.s = (c.s * 0.9).min(1.);
    }
    c
}

struct Engine<'a> {
    ts: &'a WindowTextSystem,
    /// The `katexEqnNo` counter.
    eqno: u32,
}

mod engine;

#[cfg(test)]
#[path = "../tests/unit/math_tests.rs"]
mod tests;
