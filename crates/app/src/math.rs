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

impl Math {
    /// 实际绘制内容的上下边界（向上为正），比排版层的 h/d 更可靠：
    /// textstyle 的分式、根号 SVG 可能伸出 vlist 的 strut，行内盒子要按墨迹来定，
    /// 否则会被行盒或元素边界裁掉顶部。
    pub fn ink_bounds(&self) -> (f32, f32) {
        let mut ascent = self.ascent;
        let mut depth = self.depth;
        for item in &self.items {
            match item {
                Item::Text { y, line, .. } => {
                    ascent = ascent.max(f32::from(line.ascent) - *y);
                    depth = depth.max(*y + f32::from(line.descent));
                }
                Item::Rect { y, h, .. } | Item::Svg { y, h, .. } => {
                    ascent = ascent.max(-y);
                    depth = depth.max(y + h);
                }
            }
        }
        (ascent, depth)
    }

    pub fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        for it in &self.items {
            match it {
                Item::Text { x, y, line } => {
                    let lh = line.ascent + line.descent;
                    let _ = line.paint(point(origin.x + px(*x), origin.y + px(*y) - line.ascent), lh, TextAlign::Left, None, window, cx);
                }
                Item::Rect { x, y, w, h, color } => {
                    // a rule (a fraction's bar, 0.04em: under a pixel) lies on whole device pixels, at least one:
                    // a quad fills only the pixels whose centres it covers, so a thinner one or one between two
                    // rows vanished, by where the equation sat (`\frac{N}{2}` with no bar, `\frac{n}{2}` with one)
                    let s = window.scale_factor();
                    let (x0, x1) = on_pixels(f32::from(origin.x) + x, *w, s);
                    let (y0, y1) = on_pixels(f32::from(origin.y) + y, *h, s);
                    window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))), *color));
                }
                Item::Svg { x, y, w, h, key, data, color } => {
                    let b = Bounds::new(point(origin.x + px(*x), origin.y + px(*y)), size(px(*w), px(*h)));
                    let _ = window.paint_svg(
                        b,
                        key.clone(),
                        Some(data.as_slice()),
                        TransformationMatrix::unit(),
                        *color,
                        cx,
                    );
                }
            }
        }
    }
}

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

impl Engine<'_> {
    fn root(&mut self, root: &El, display: bool, fs: f32, color: Hsla) -> Math {
        let cx = Ctx { fs, family: "KaTeX_Main", bold: false, italic: false, color, align: 0., cb: None };
        // The root strut of `.katex` (KaTeX_Main, line-height 1.2).
        let (asc_min, desc_min) = ((0.903 + 0.0125) * fs, (0.272 + 0.0125) * fs);
        let Some(html) = root.find("katex-html") else {
            return Math { width: 0., ascent: asc_min, depth: desc_min, items: vec![], tag: None };
        };
        let mut lines = vec![Bx::default()];
        let mut tag = None;
        for k in html.els() {
            if k.has("newline") {
                lines.push(Bx::default());
            } else if k.has("tag") {
                let b = self.el(k, &cx, &html.class, false);
                tag = Some(Box::new(Math { width: b.w, ascent: b.h, depth: b.d, items: b.items, tag: None }));
            } else {
                let b = self.el(k, &cx, &html.class, false);
                lines.last_mut().unwrap().append(b);
            }
        }
        let width = lines.iter().fold(0f32, |a, l| a.max(l.w));
        let align = if display { 0.5 } else { 0. };
        let mut items = vec![];
        let mut y = 0.;
        let mut ascent = 0.;
        let mut depth = 0.;
        for (i, mut l) in lines.into_iter().enumerate() {
            let (h, d) = (l.h.max(asc_min), l.d.max(desc_min));
            if i == 0 {
                ascent = h;
            } else {
                y += depth + h;
            }
            depth = d;
            let dx = align * (width - l.w);
            for it in &mut l.items {
                it.shift(dx, y);
            }
            items.append(&mut l.items);
        }
        Math { width, ascent, depth: y + depth, items, tag }
    }

    fn apply(&self, e: &El, parent: &[String], cx: &mut Ctx) {
        if e.has("sizing") || e.has("fontsize-ensurer") {
            let num = |p: &str| e.class.iter().find_map(|c| c.strip_prefix(p)?.parse::<usize>().ok());
            if let (Some(a), Some(b)) = (num("reset-size"), num("size"))
                && (1..=11).contains(&a)
                && (1..=11).contains(&b)
            {
                cx.fs *= SIZES[b - 1] / SIZES[a - 1];
            }
        }
        for (cls, fam, bold, italic) in FONT_RULES {
            if e.any(cls) {
                if let Some(f) = fam {
                    cx.family = f;
                }
                if let Some(b) = bold {
                    cx.bold = *b;
                }
                if let Some(i) = italic {
                    cx.italic = *i;
                }
            }
        }
        if e.has("delimsizing") {
            for (c, f) in [("size1", "KaTeX_Size1"), ("size2", "KaTeX_Size2"), ("size3", "KaTeX_Size3"), ("size4", "KaTeX_Size4")]
            {
                if e.has(c) {
                    cx.family = f;
                }
            }
        }
        if parent.iter().any(|c| c == "delim-size1") {
            cx.family = "KaTeX_Size1";
        } else if parent.iter().any(|c| c == "delim-size4") {
            cx.family = "KaTeX_Size4";
        }
        if e.has("op-symbol") {
            if e.has("small-op") {
                cx.family = "KaTeX_Size1";
            } else if e.has("large-op") {
                cx.family = "KaTeX_Size2";
            }
        }
        if let Some(c) = e.style("color").and_then(css_color) {
            cx.color = c;
        }
        if e.any(&["msupsub", "svg-align", "cd-label-left"]) {
            cx.align = 0.;
        } else if e.any(&["x-arrow", "mover", "munder"]) {
            cx.align = 0.5;
        } else if e.has("cd-label-right") {
            cx.align = 1.;
        }
        if e.has("vlist-t") {
            let p = |c: &str| parent.iter().any(|x| x == c);
            if p("mfrac") || p("op-limits") || p("accent") || p("col-align-c") {
                cx.align = 0.5;
            } else if p("col-align-l") {
                cx.align = 0.;
            } else if p("col-align-r") {
                cx.align = 1.;
            }
        }
    }

    fn text(&mut self, t: &str, cx: &Ctx, out: &mut Bx) {
        if t.is_empty() {
            return;
        }
        let font = Font {
            family: cx.family.into(),
            features: FontFeatures::default(),
            // 公式里的 `\text{中文}`：Windows 用雅黑，macOS 用苹方。
            fallbacks: Some(FontFallbacks::from_fonts(vec![
                "Microsoft YaHei UI".into(),
                "Microsoft YaHei".into(),
                "PingFang SC".into(),
            ])),
            weight: if cx.bold { FontWeight::BOLD } else { FontWeight::NORMAL },
            style: if cx.italic { FontStyle::Italic } else { FontStyle::Normal },
        };
        let run = TextRun {
            len: t.len(),
            font,
            color: cx.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = self.ts.shape_line(SharedString::from(t.to_string()), px(cx.fs), &[run], None);
        let (asc, desc) = (f32::from(line.ascent), f32::from(line.descent));
        // The inline box of `line-height: 1.2`.
        let half = (1.2 * cx.fs - asc - desc) / 2.;
        let w = f32::from(line.width);
        out.items.push(Item::Text { x: out.w, y: 0., line });
        out.w += w;
        out.h = out.h.max(asc + half);
        out.d = out.d.max(desc + half);
        out.lines = true;
    }

    fn el(&mut self, e: &El, pcx: &Ctx, parent: &[String], atomic: bool) -> Bx {
        let mut cx = pcx.clone();
        self.apply(e, parent, &mut cx);
        if e.name == "svg" || e.has("vlist-s") || e.has("mathml") {
            return Bx::default();
        }
        if e.has("vlist-t") {
            return self.vlist(e, &cx);
        }
        let fs = cx.fs;
        let ib = atomic || e.any(INLINE_BLOCK);
        let block = e.has("overlay");

        // Margins, padding and borders.
        let (mut ml, mut mr) = (0., 0.);
        if e.has("root") && parent.iter().any(|c| c == "sqrt") {
            (ml, mr) = (0.277_777_8 * fs, -0.555_555_6 * fs);
        }
        if e.has("angl") {
            mr = 0.03889 * fs;
        }
        if e.has("cancel-lap") {
            (ml, mr) = (-0.2 * fs, -0.2 * fs);
        }
        if let Some(m) = e.style("margin") {
            let s = sides(m);
            ml = len(s[3], fs, cx.cb).unwrap_or(0.);
            mr = len(s[1], fs, cx.cb).unwrap_or(0.);
        }
        if let Some(v) = e.style("margin-left").and_then(|v| len(v, fs, cx.cb)) {
            ml = v;
        }
        if let Some(v) = e.style("margin-right").and_then(|v| len(v, fs, cx.cb)) {
            mr = v;
        }
        let (mut pl, mut pr) = (0., 0.);
        for (c, l, r) in [
            ("x-arrow-pad", 0.5, 0.5),
            ("cd-arrow-pad", 0.27778, 0.55556),
            ("boxpad", 0.3, 0.3),
            ("cancel-pad", 0.2, 0.2),
            ("anglpad", 0.03889, 0.03889),
        ] {
            if e.has(c) {
                (pl, pr) = (l * fs, r * fs);
            }
        }
        if let Some(v) = e.style("padding-left").and_then(|v| len(v, fs, cx.cb)) {
            pl = v;
        }
        if let Some(v) = e.style("padding-right").and_then(|v| len(v, fs, cx.cb)) {
            pr = v;
        }
        // [top, right, bottom, left] widths and styles (0 none, 1 solid, 2 dashed).
        let mut bw = [0f32; 4];
        let mut bs = [0u8; 4];
        let mut border_box = false;
        if e.any(&["frac-line", "overline-line", "underline-line", "hline"]) {
            bs[2] = 1;
        }
        if e.has("hdashline") {
            bs[2] = 2;
        }
        if e.has("rule") {
            bs = [1; 4];
        }
        if e.any(&["fbox", "fcolorbox"]) {
            bw = [0.04 * fs; 4];
            bs = [1; 4];
            border_box = true;
        }
        if e.has("sout") {
            bw[2] = 0.08 * fs;
            bs[2] = 1;
        }
        if e.has("angl") {
            bw[0] = 0.049 * fs;
            bw[1] = 0.049 * fs;
            bs[0] = 1;
            bs[1] = 1;
            border_box = true;
        }
        let style_of = |v: &str| match v {
            "solid" => 1,
            "dashed" => 2,
            _ => 0,
        };
        if let Some(v) = e.style("border-style") {
            let s = sides(v);
            for i in 0..4 {
                bs[i] = style_of(s[i]);
            }
        }
        if let Some(v) = e.style("border-width") {
            let s = sides(v);
            for i in 0..4 {
                bw[i] = len(s[i], fs, None).unwrap_or(0.);
            }
        }
        let mut bcolor = cx.color;
        if let Some(c) = e.style("border-color").and_then(css_color) {
            bcolor = c;
        }
        for (i, side) in ["top", "right", "bottom", "left"].iter().enumerate() {
            if let Some(v) = e.style(&format!("border-{side}-width")).and_then(|v| len(v, fs, None)) {
                bw[i] = v;
            }
            if let Some(v) = e.style(&format!("border-{side}-style")) {
                bs[i] = style_of(v);
            }
        }
        for i in 0..4 {
            bw[i] = if bs[i] == 0 { 0. } else { snap(bw[i]) };
        }

        // In-flow children.
        let lap = e.any(&["llap", "rlap", "clap"]);
        let mut flow = Bx::default();
        if e.has("eqn-num") {
            // `.eqn-num::before { counter-increment: katexEqnNo; content: "(" counter(katexEqnNo) ")" }`
            self.eqno += 1;
            self.text(&format!("({})", self.eqno), &cx, &mut flow);
        }
        for k in &e.kids {
            match k {
                N::Text(t) => self.text(t, &cx, &mut flow),
                N::El(c) => {
                    if c.name == "svg" || c.any(ABS) || (lap && c.has("inner")) {
                        continue;
                    }
                    let b = self.el(c, &cx, &e.class, false);
                    let is_block = c.has("overlay");
                    let lines = flow.lines;
                    flow.append(b);
                    if is_block {
                        flow.lines = lines;
                    }
                }
            }
        }
        let content_lines = flow.lines;
        if lap && let Some(inner) = e.els().find(|c| c.has("inner")) {
            let mut b = self.el(inner, &cx, &e.class, false);
            let dx = if e.has("llap") {
                -b.w
            } else if e.has("clap") {
                -b.w / 2.
            } else {
                0.
            };
            for it in &mut b.items {
                it.shift(flow.w + dx, 0.);
            }
            flow.items.append(&mut b.items);
            flow.h = flow.h.max(b.h);
            flow.d = flow.d.max(b.d);
        }

        // Width.
        let mut pct = flow.pct;
        let mut cw = flow.w;
        if ib || block {
            let hpad = pl + pr + bw[1] + bw[3];
            let mut width = e.style("width").and_then(|v| len(v, fs, cx.cb));
            if e.style("width").is_some_and(|v| v.ends_with('%')) && cx.cb.is_none() {
                pct = true;
            }
            if width.is_none() && e.any(FULL_WIDTH) {
                match cx.cb {
                    Some(w) => width = Some(if border_box { w } else { w - hpad }),
                    None => pct = true,
                }
            }
            if e.has("thinbox") {
                width = Some(0.);
            }
            if e.has("nulldelimiter") {
                width = Some(0.12 * fs);
            }
            if let Some(w) = width {
                cw = if border_box && !e.any(FULL_WIDTH) { w - hpad } else { w };
                if border_box && e.any(FULL_WIDTH) {
                    cw = w - hpad;
                }
            } else if pct && e.any(FULL_WIDTH) {
                cw = 0.;
            }
            let mut minw = e.style("min-width").and_then(|v| len(v, fs, cx.cb)).unwrap_or(0.);
            if e.has("vertical-separator") {
                minw = minw.max(1.);
            }
            cw = cw.max(minw);
        }
        if e.has("accent-body") && !e.has("accent-full") {
            cw = 0.;
        }
        if lap || (e.has("mtr-glue") && ib) {
            cw = 0.;
        }

        // Vertical extent.
        let (mut top, mut bottom) = if (ib || block) && !content_lines {
            let mut hgt = e.style("height").and_then(|v| len(v, fs, None)).unwrap_or(flow.h);
            if e.any(&["frac-line", "overline-line", "underline-line", "hline", "hdashline", "rule"]) {
                hgt = hgt.max(1.);
            }
            let total = if border_box { hgt.max(bw[0] + bw[2]) } else { hgt + bw[0] + bw[2] };
            (-total, 0.)
        } else {
            (-flow.h, flow.d)
        };
        let x0 = ml;
        let x1 = ml + bw[3] + pl + cw + pr + bw[1];
        let content_x = ml + bw[3] + pl;
        let mut items = vec![];
        if let Some(c) = e.style("background-color").and_then(css_color) {
            items.push(Item::Rect { x: x0, y: top, w: x1 - x0, h: bottom - top, color: c });
        }
        for mut it in flow.items {
            it.shift(content_x, 0.);
            items.push(it);
        }
        self.borders(&mut items, [x0, top, x1, bottom], bw, bs, bcolor);

        // Absolutely positioned children: SVGs and stretchy pieces.
        let pad_box = [ml + bw[3], top + bw[0], x1 - bw[1], bottom - bw[2]];
        let clip = e.any(&["hide-tail", "stretchy"]).then_some(pad_box);
        let own_h = e.style("height").and_then(|v| len(v, fs, None));
        for c in e.els() {
            if c.name == "svg" {
                self.svg(c, &cx, pad_box, own_h, clip, &mut items);
            } else if c.any(ABS) {
                let pw = pad_box[2] - pad_box[0];
                let (f, at) = if c.has("halfarrow-left") {
                    (0.502, 0.)
                } else if c.has("halfarrow-right") {
                    (0.502, 1.)
                } else if c.has("brace-left") {
                    (0.251, 0.)
                } else if c.has("brace-center") {
                    (0.5, -1.)
                } else {
                    (0.251, 1.)
                };
                let w = pw * f;
                let x = if at < 0. { pad_box[0] + pw * 0.25 } else { pad_box[0] + at * (pw - w) };
                let mut ccx = cx.clone();
                self.apply(c, &e.class, &mut ccx);
                let h = c.style("height").and_then(|v| len(v, ccx.fs, None));
                let r = [x, pad_box[1], x + w, pad_box[1] + h.unwrap_or(0.)];
                for s in c.els().filter(|s| s.name == "svg") {
                    self.svg(s, &ccx, r, h, Some(r), &mut items);
                }
            }
        }

        // vertical-align shifts the baseline; position: relative offsets paint only.
        let mut v = e.style("vertical-align").and_then(|v| len(v, fs, None)).unwrap_or(0.);
        if !ib && !block && e.style("vertical-align").is_none() {
            v = 0.;
        }
        let dx = e
            .style("left")
            .and_then(|v| len(v, fs, cx.cb))
            .or_else(|| e.style("right").and_then(|v| len(v, fs, cx.cb)).map(|r| -r))
            .unwrap_or(0.);
        let dy = e
            .style("top")
            .and_then(|v| len(v, fs, None))
            .or_else(|| e.style("bottom").and_then(|v| len(v, fs, None)).map(|b| -b))
            .unwrap_or(0.);
        if v != 0. || dx != 0. || dy != 0. {
            for it in &mut items {
                it.shift(dx, dy - v);
            }
        }
        top -= v;
        bottom -= v;
        Bx {
            w: x1 + mr,
            h: -top,
            d: bottom,
            items,
            lines: ib || block || content_lines || ml != 0. || mr != 0. || pl != 0. || pr != 0.,
            pct,
        }
    }

    fn borders(&self, items: &mut Vec<Item>, [x0, y0, x1, y1]: [f32; 4], bw: [f32; 4], bs: [u8; 4], color: Hsla) {
        let w = x1 - x0;
        let h = y1 - y0;
        let rects = [
            (x0, y0, w, bw[0]),
            (x1 - bw[1], y0, bw[1], h),
            (x0, y1 - bw[2], w, bw[2]),
            (x0, y0, bw[3], h),
        ];
        for (i, (x, y, rw, rh)) in rects.into_iter().enumerate() {
            if bw[i] <= 0. || rw <= 0. || rh <= 0. {
                continue;
            }
            if bs[i] == 2 {
                // Dashes three border-widths long.
                let horizontal = i % 2 == 0;
                let total = if horizontal { rw } else { rh };
                let dash = (bw[i] * 3.).max(2.);
                let mut t = 0.;
                // 恶意超宽公式里一条虚线可能覆盖上百万像素：硬上限防止无限涨内存。
                let mut segments = 0;
                while t < total && segments < 4096 {
                    let l = dash.min(total - t);
                    let (dx, dy, dw, dh) = if horizontal { (t, 0., l, rh) } else { (0., t, rw, l) };
                    items.push(Item::Rect { x: x + dx, y: y + dy, w: dw, h: dh, color });
                    t += dash * 2.;
                    segments += 1;
                }
            } else {
                items.push(Item::Rect { x, y, w: rw, h: rh, color });
            }
        }
    }

    /// `.katex svg { position: absolute; width: 100%; height: inherit }`.
    fn svg(&self, s: &El, cx: &Ctx, cb: [f32; 4], parent_h: Option<f32>, clip: Option<[f32; 4]>, items: &mut Vec<Item>) {
        let fs = cx.fs;
        let cbw = cb[2] - cb[0];
        let w = s.style("width").and_then(|v| len(v, fs, Some(cbw))).unwrap_or(cbw);
        let h = parent_h.or_else(|| s.attr("height").and_then(|v| len(v, fs, None))).unwrap_or(cb[3] - cb[1]);
        if w <= 0. || h <= 0. {
            return;
        }
        let (x, y) = (cb[0], cb[1]);
        let vb: Option<Vec<f32>> = s.attr("viewBox").map(|v| v.split_whitespace().filter_map(|n| n.parse().ok()).collect());
        let mut body = String::new();
        for k in s.els() {
            body.push('<');
            body.push_str(&k.name);
            for (a, v) in &k.attrs {
                // Lengths in em (stroke widths) resolve against the svg font size.
                let v = match len(v, fs, None) {
                    Some(n) if v.ends_with("em") => format!("{n}"),
                    _ => v.clone(),
                };
                body.push_str(&format!(" {a}=\"{}\"", v.replace('"', "&quot;")));
            }
            if k.name == "line" {
                body.push_str(" stroke=\"black\"");
            }
            body.push_str("/>");
        }
        let (rect, view) = match vb {
            Some(vb) if vb.len() == 4 && vb[2] > 0. && vb[3] > 0. => {
                let par = s.attr("preserveAspectRatio").unwrap_or("xMidYMid meet");
                let (sx, sy, ox, oy) = if par.starts_with("none") {
                    (w / vb[2], h / vb[3], 0., 0.)
                } else {
                    let sc = if par.contains("slice") { (w / vb[2]).max(h / vb[3]) } else { (w / vb[2]).min(h / vb[3]) };
                    let fx = if par.contains("xMin") {
                        0.
                    } else if par.contains("xMax") {
                        1.
                    } else {
                        0.5
                    };
                    let fy = if par.contains("YMin") {
                        0.
                    } else if par.contains("YMax") {
                        1.
                    } else {
                        0.5
                    };
                    (sc, sc, fx * (w - vb[2] * sc), fy * (h - vb[3] * sc))
                };
                // Visible part: the svg viewport, clipped by an overflow:hidden parent.
                let mut r = [x, y, x + w, y + h];
                if let Some(c) = clip {
                    r = [r[0].max(c[0]), r[1].max(c[1]), r[2].min(c[2]), r[3].min(c[3])];
                }
                if r[2] - r[0] <= 0.01 || r[3] - r[1] <= 0.01 {
                    return;
                }
                let ux = vb[0] + (r[0] - x - ox) / sx;
                let uy = vb[1] + (r[1] - y - oy) / sy;
                let view = [ux, uy, (r[2] - r[0]) / sx, (r[3] - r[1]) / sy];
                (r, view)
            }
            _ => ([x, y, x + w, y + h], [0., 0., w, h]),
        };
        let markup = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"{} {} {} {}\" preserveAspectRatio=\"none\">{body}</svg>",
            rect[2] - rect[0],
            rect[3] - rect[1],
            view[0],
            view[1],
            view[2],
            view[3],
        );
        items.push(Item::Svg {
            x: rect[0],
            y: rect[1],
            w: rect[2] - rect[0],
            h: rect[3] - rect[1],
            key: svg_key(&markup),
            data: Rc::new(markup.into_bytes()),
            color: cx.color,
        });
    }

    /// `.vlist-t`: an inline-table whose first row's cell (`.vlist`, bottom
    /// aligned, height H) holds zero-height blocks shifted by `top`; each
    /// block's baseline sits `top + pstrut` below the table baseline.
    fn vlist(&mut self, e: &El, cx: &Ctx) -> Bx {
        let rows: Vec<&El> = e.els().filter(|r| r.has("vlist-r")).collect();
        fn cell(r: &El, fs: f32) -> Option<(Option<f32>, &El)> {
            r.els().find(|c| c.has("vlist")).map(|c| (c.style("height").and_then(|v| len(v, fs, None)), c))
        }
        let mut out = Bx { lines: true, ..Default::default() };
        let Some((h, cell1)) = rows.first().and_then(|r| cell(r, cx.fs)) else { return out };
        out.h = h.unwrap_or(0.);
        out.d = rows.get(1).and_then(|r| cell(r, cx.fs)).and_then(|(d, _)| d).unwrap_or(0.);
        struct Entry {
            ml: f32,
            mr: f32,
            y: f32,
            cx: Ctx,
            b: Bx,
        }
        let lay = |eng: &mut Self, w: &El, wcx: &Ctx| -> (f32, Bx) {
            let mut flow = Bx::default();
            let mut pstrut = 0.;
            for k in &w.kids {
                match k {
                    N::El(c) if c.has("pstrut") => {
                        pstrut = c.style("height").and_then(|v| len(v, wcx.fs, None)).unwrap_or(0.);
                    }
                    N::El(c) => {
                        let b = eng.el(c, wcx, &w.class, true);
                        flow.append(b);
                    }
                    N::Text(t) => eng.text(t, wcx, &mut flow),
                }
            }
            (pstrut, flow)
        };
        let mut entries = vec![];
        let wrappers: Vec<&El> = cell1.els().collect();
        for w in &wrappers {
            let mut wcx = cx.clone();
            self.apply(w, &cell1.class, &mut wcx);
            let fs = wcx.fs;
            let top = w.style("top").and_then(|v| len(v, fs, None)).unwrap_or(0.);
            let ml = w.style("margin-left").and_then(|v| len(v, fs, None)).unwrap_or(0.);
            let mr = w.style("margin-right").and_then(|v| len(v, fs, None)).unwrap_or(0.);
            let (pstrut, b) = lay(self, w, &wcx);
            entries.push(Entry { ml, mr, y: top + pstrut, cx: wcx, b });
        }
        let cell_w = entries.iter().fold(0f32, |a, en| a.max(en.ml + en.b.w + en.mr));
        for (en, w) in entries.iter_mut().zip(&wrappers) {
            if en.b.pct {
                en.cx.cb = Some(cell_w - en.ml - en.mr);
                en.b = lay(self, w, &en.cx).1;
            }
            let x = en.ml + en.cx.align * (cell_w - en.ml - en.mr - en.b.w);
            for mut it in std::mem::take(&mut en.b.items) {
                it.shift(x, en.y);
                out.items.push(it);
            }
        }
        out.w = cell_w;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FONTS, FONT_PX, claim_block, inline_tex, is_block, on_pixels, parse, render_html, snap,
        standalone_dollar_block, standalone_environment, valid,
    };

    #[test]
    fn block_detection() {
        assert!(is_block("\\begin{align}a&=b\\end{align}"));
        assert!(is_block("\\begin\n{CD}A @>>> B\\end{CD}"));
        assert!(is_block("x\\tag{1}"));
        assert!(!is_block("\\begin{align*}a\\end{align*}"));
        assert!(!is_block("\\frac{a}{b}"));
    }

    #[test]
    fn multiline_equations_are_display_math() {
        assert!(is_block("V &= I R \\\nQ_c &= 2I"));
    }

    /// 行内公式只接管真正像数学的 `$…$`：价格、空串、首尾空白、数字区间一律留在正文。
    #[test]
    fn inline_math_claims_only_math() {
        for source in [
            "$E = mc^2$",
            "$\\alpha + \\beta$",
            "$x$",
            "$\\frac{a}{b}$",
            "$1/2$",
            "$\\sum_{i=1}^{n} i^2$",
        ] {
            assert!(inline_tex(source, None).is_some(), "{source}");
        }
        for source in [
            "$5 and $",   // 价格区间的前半截，结尾空白
            "$5$",        // 纯数字
            "$100$",      // 纯数字
            "$5-$",       // 价格后的连字符
            "$ x $",      // 首尾空白，更像正文
            "$ $",        // 空公式
            "$$",         // 空
            "$\\frac{a$", // KaTeX 语法错误
            "$\\notacommand{x}$",
        ] {
            assert!(inline_tex(source, None).is_none(), "{source}");
        }
        // 闭合 `$` 后紧跟数字：价格，不接管（Pandoc 规则）
        assert!(inline_tex("$5 and $", Some(b'1')).is_none());
    }

    /// 独占一段的 `\begin{...}` 环境按块级公式处理，散落在正文里的不算；
    /// 环境名必须在 KaTeX 数学环境白名单里。
    #[test]
    fn block_environments_are_recognized() {
        assert!(standalone_environment(
            "\\begin{align}\na &= b \\\\\nc &= d\n\\end{align}"
        )
        .is_some());
        assert!(standalone_environment("\\begin{equation}E = mc^2\\end{equation}").is_some());
        assert!(standalone_environment("\\begin{bmatrix}a & b\\\\ c & d\\end{bmatrix}").is_some());
        assert!(standalone_environment("\\begin{align*}a\\end{align*}").is_some());
        assert!(standalone_environment("\\begin{document}x\\end{document}").is_none());
        assert!(standalone_environment("\\begin{align}a\\end{align*}").is_none());
        assert!(standalone_environment("前文 \\begin{align}a\\end{align}").is_none());
        assert!(standalone_environment("\\begin{align}未闭合").is_none());
        // 单行 `$$…$$` 的段落形态
        assert_eq!(standalone_dollar_block("$$E = mc^2$$"), Some("E = mc^2"));
        assert_eq!(standalone_dollar_block("  $$ \\frac{a}{b} $$  "), Some("\\frac{a}{b}"));
        assert_eq!(standalone_dollar_block("$$$$"), None);
        assert_eq!(standalone_dollar_block("$$a$$ b $$"), None);
    }

    fn mdast(source: &str) -> markdown::mdast::Node {
        let mut options = markdown::ParseOptions::gfm();
        options.constructs.math_text = true;
        options.constructs.math_flow = true;
        markdown::to_mdast(source, &options).expect("解析 Markdown")
    }

    fn inline_sources(ast: &markdown::mdast::Node, source: &str) -> Vec<(String, Option<u8>)> {
        let mut out = Vec::new();
        collect_math(ast, source, &mut out, &mut 0, &mut Vec::new(), &mut Vec::new(), &mut Vec::new());
        out
    }

    /// 单行 `$$…$$`（mdast 给的是 Paragraph([InlineMath])）与带首行 meta 的
    /// `Node::Math` 都要按块级公式接管。
    #[test]
    fn block_claims_single_line_dollar_and_meta() {
        for (src, tex) in [
            ("$$E = mc^2$$", "E = mc^2"),
            ("$$ \\frac{a}{b} $$", "\\frac{a}{b}"),
            ("$$\\int_0^1 x^2\\,dx$$", "\\int_0^1 x^2\\,dx"),
        ] {
            let ast = mdast(src);
            let node = ast.children().and_then(|c| c.first()).expect(src);
            let claimed = claim_block(node, src).unwrap_or_else(|| panic!("{src} 未接管"));
            assert!(claimed.display, "{src}");
            assert_eq!(claimed.tex, tex, "{src}");
            assert!(render_html(&claimed.tex, true).is_some(), "{src}");
        }
        // `$$ a=b\nc=d\n$$`：首行在 meta，其余在 value，要拼回同一公式。
        let src = "$$ a=b\nc=d\n$$";
        let ast = mdast(src);
        let node = ast.children().and_then(|c| c.first()).unwrap();
        let claimed = claim_block(node, src).expect("meta 块级公式");
        assert_eq!(claimed.tex, "a=b\\\\\nc=d");
        assert!(render_html(&claimed.tex, true).is_some());
    }

    /// 公式里的行尾空格（Break）、`a*b*c`（Emphasis）、`<x,y>`（Html）、
    /// `[a,b](x)`（Link）都不该让 `\begin{…}` 段落被误拒。
    #[test]
    fn block_claims_environments_with_inline_markup() {
        for src in [
            "\\begin{align}a &= b \\\\   \nc &= d\\end{align}",
            "\\begin{align} a*b+c*d \\end{align}",
            "\\begin{align} <x, y> \\end{align}",
            "\\begin{align} [a,b](x) \\end{align}",
            "\\begin{align*} a &= b \\end{align*}",
            "\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}",
        ] {
            let ast = mdast(src);
            let node = ast.children().and_then(|c| c.first()).expect(src);
            let claimed = claim_block(node, src).unwrap_or_else(|| panic!("{src} 未接管"));
            assert_eq!(claimed.tex, src.trim(), "{src}");
            assert!(render_html(&claimed.tex, true).is_some(), "{src}");
        }
        for src in ["\\begin{align}a &= b", "前文 \\begin{align}a\\end{align}"] {
            let ast = mdast(src);
            let node = ast.children().and_then(|c| c.first()).expect(src);
            assert!(claim_block(node, src).is_none(), "{src}");
        }
    }

    /// 中文紧邻价格不能当公式：不含反斜杠却含 CJK、或数字开头紧跟中文，直接拒绝；
    /// 同时真正的行内公式（含 `\text{中文}`）仍然接管。
    #[test]
    fn inline_rejects_cjk_prices_and_keeps_following_math() {
        for src in ["花了$5买了$x$个", "门票$5，公式$E=mc^2$"] {
            let ast = mdast(src);
            let inline = inline_sources(&ast, src);
            assert!(!inline.is_empty(), "{src} 应有候选");
            for (source, after) in &inline {
                assert!(inline_tex(source, *after).is_none(), "{src}: {source}");
            }
        }
        // 行内公式在价格之前时不受影响；价格本身仍保持原文。
        let src = "先看公式$x$，门票$5";
        let ast = mdast(src);
        let inline = inline_sources(&ast, src);
        let claimed: Vec<&str> = inline
            .iter()
            .filter(|(source, after)| inline_tex(source, *after).is_some())
            .map(|(source, _)| source.as_str())
            .collect();
        assert_eq!(claimed, vec!["$x$"], "{inline:?}");
        // 注：`$5，公式$E=mc^2$` 只有 3 个 `$`，markdown-rs 会把第一对配成一个节点，
        // 后续公式的 `$` 已被配掉，插件只能保证不再把价格渲染成公式、原文完整保留。
        let src = "门票$5，公式$E=mc^2$";
        let ast = mdast(src);
        let inline = inline_sources(&ast, src);
        assert_eq!(inline.len(), 1);
        assert_eq!(inline[0].0, "$5，公式$");
        assert_eq!(inline[0].1, Some(b'E'));
        assert!(inline.iter().all(|(source, after)| inline_tex(source, *after).is_none()));
        // 命令 + 中文（\text）是合法公式。
        assert!(inline_tex("$\\text{中文} + x$", None).is_some());
        assert!(inline_tex("$5买了$", None).is_none());
        assert!(inline_tex("$5，公式$", None).is_none());
    }

    /// 验收口径里的公式类型都能被 KaTeX 接受：分数、积分、矩阵、对齐。
    #[test]
    fn display_maths_render() {
        for src in [
            "\\frac{a}{b}",
            "\\int_0^1 x^2 \\, dx",
            "\\begin{bmatrix} a & b \\\\ c & d \\end{bmatrix}",
            "\\begin{aligned} a &= b \\\\ c &= d \\end{aligned}",
            "\\begin{align} a &= b \\\\ c &= d \\end{align}",
        ] {
            assert!(render_html(src, true).is_some(), "{src}");
        }
    }

    /// 用 TextView 同款解析器（GFM + math_text/math_flow）切分验收文章：
    /// 行内公式被接管，价格与代码里的 `$` 保持原文，块级公式落在 Math 节点上。
    #[test]
    fn article_math_split_is_correct() {
        const SAMPLE: &str = r#"行内 $E = mc^2$ 与 $\alpha + \beta$ 以及 $x = \frac{-b}{2a}$。

价格 $5 和 $10，区间 $5-$10 元，行内代码 `$PATH`。

```bash
echo "$HOME costs $5"
```

$$
\frac{a}{b} + \int_0^1 x^2\,dx
$$

\begin{align}
a &= b \\
c &= d
\end{align}
"#;

        let mut options = markdown::ParseOptions::gfm();
        options.constructs.math_text = true;
        options.constructs.math_flow = true;
        let ast = markdown::to_mdast(SAMPLE, &options).expect("解析验收文章");

        let mut inline = Vec::new();
        let mut blocks = 0;
        let mut code_blocks = Vec::new();
        let mut inline_codes = Vec::new();
        let mut environments = Vec::new();
        collect_math(&ast, SAMPLE, &mut inline, &mut blocks, &mut code_blocks, &mut inline_codes, &mut environments);

        let claimed: Vec<&str> = inline
            .iter()
            .filter(|(source, after)| inline_tex(source, *after).is_some())
            .map(|(source, _)| source.as_str())
            .collect();
        assert_eq!(
            claimed,
            vec!["$E = mc^2$", "$\\alpha + \\beta$", "$x = \\frac{-b}{2a}$"],
            "只有真正的数学被接管"
        );
        // 价格：第一对 `$` 后面紧跟数字，第二对也落在价格区间里。
        assert!(inline.iter().any(|(source, after)| source == "$5 和 $" && *after == Some(b'1')));
        for (source, _) in &inline {
            if source.contains("5") && !source.contains('\\') {
                assert!(inline_tex(source, Some(b'1')).is_none(), "{source}");
            }
        }
        // `$PATH` 是行内代码，不在公式候选里。
        assert!(inline_codes.iter().any(|code| code == "$PATH"));
        assert!(!inline.iter().any(|(source, _)| source == "$PATH$"));
        // 围栏代码块与块级公式都还在原来的位置。
        assert!(code_blocks.iter().any(|code| code.contains("echo \"$HOME costs $5\"")));
        assert_eq!(blocks, 1, "$$ 块级公式");
        assert_eq!(environments.len(), 1, "\\begin{{align}} 独占段落");
        assert!(standalone_environment(&environments[0]).is_some());
    }

    fn collect_math(
        node: &markdown::mdast::Node,
        source: &str,
        inline: &mut Vec<(String, Option<u8>)>,
        blocks: &mut usize,
        code_blocks: &mut Vec<String>,
        inline_codes: &mut Vec<String>,
        environments: &mut Vec<String>,
    ) {
        match node {
            markdown::mdast::Node::InlineMath(_) => {
                if let Some(position) = node.position() {
                    inline.push((
                        source[position.start.offset..position.end.offset].to_string(),
                        source.as_bytes().get(position.end.offset).copied(),
                    ));
                }
            }
            markdown::mdast::Node::Math(math) => {
                assert!(!math.value.trim().is_empty());
                *blocks += 1;
            }
            markdown::mdast::Node::Code(code) => code_blocks.push(code.value.clone()),
            markdown::mdast::Node::InlineCode(code) => inline_codes.push(code.value.clone()),
            markdown::mdast::Node::Paragraph(paragraph) => {
                if let Some(position) = node.position() {
                    let text = source[position.start.offset..position.end.offset].to_string();
                    if standalone_environment(&text).is_some() {
                        environments.push(text);
                    }
                }
                let _ = paragraph;
            }
            _ => {}
        }
        if let Some(children) = node.children() {
            for child in children {
                collect_math(child, source, inline, blocks, code_blocks, inline_codes, environments);
            }
        }
    }

    /// DirectWrite and fontdb pick faces by these bits, not the face name:
    /// upstream marks every face Regular, so Windows drew `(` from Main-Italic (#214).
    #[test]
    fn katex_faces_carry_their_style_bits() {
        let be = |d: &[u8], o: usize| u16::from_be_bytes([d[o], d[o + 1]]) as usize;
        let table = |d: &[u8], tag: &[u8]| {
            (0..be(d, 4))
                .map(|i| 12 + 16 * i)
                .find(|&o| &d[o..o + 4] == tag)
                .map(|o| u32::from_be_bytes(d[o + 8..o + 12].try_into().unwrap()) as usize)
                .unwrap()
        };
        let mut n = 0;
        for (p, d) in FONTS.iter() {
            let sub = p.rsplit('-').next().unwrap();
            let (it, bd) = (sub.contains("Italic"), sub.contains("Bold"));
            let (fs, ms) = (be(d, table(d, b"OS/2") + 62), be(d, table(d, b"head") + 44));
            assert_eq!(
                (fs & 1 != 0, fs & 0x20 != 0, fs & 0x40 != 0),
                (it, bd, !it && !bd),
                "{p} fsSelection"
            );
            assert_eq!((ms & 2 != 0, ms & 1 != 0), (it, bd), "{p} macStyle");
            n += 1;
        }
        assert_eq!(n, 20);
    }

    #[test]
    fn katex_html_parses() {
        let html = render_html("\\frac{a}{b}+\\sqrt{x}", false).unwrap();
        let root = parse(&html).unwrap();
        assert!(root.find("katex-html").is_some());
        assert!(root.find("frac-line").is_some());
        assert!(render_html("\\frac{a", false).is_none());
        assert!(!valid("\\frac{a"));
        assert!(valid("\\frac{a}{b}"));
    }

    /// A fraction's bar (0.04em, half a pixel once snapped) is drawn whole device pixels thick
    /// wherever the equation sits: the numerator's height (`N`, `N^2`, `\sqrt{N}`, a fraction in it)
    /// moves it by any part of a pixel, and none of those may lose it.
    #[test]
    fn a_fraction_bar_is_always_on_a_pixel() {
        for src in [
            "\\frac{n}{2}",
            "\\frac{N}{2}",
            "\\frac{N^2}{2}",
            "\\frac{\\sqrt{N}}{2}",
            "\\frac{\\frac{N}{2}}{3}",
            "\\frac{A_1}{B}",
        ] {
            let root = parse(&render_html(src, false).unwrap()).unwrap();
            let bar = root.find("frac-line").unwrap_or_else(|| panic!("{src}: no bar"));
            assert_eq!(bar.style("border-bottom-width"), Some("0.04em"), "{src}");
        }
        let h = snap(0.04 * FONT_PX);
        assert_eq!(h, 0.5);
        for scale in [1., 1.5, 2., 3.] {
            for i in 0..400 {
                let y = 30. + i as f32 / 97.;
                let (a, b) = on_pixels(y, h, scale);
                let (da, db) = (a * scale, b * scale);
                assert!(
                    (da - da.round()).abs() < 1e-3 && (db - db.round()).abs() < 1e-3,
                    "{y} at {scale}x: {da}..{db}"
                );
                assert!(db - da >= 0.999, "{y} at {scale}x: {da}..{db}");
                // never more than half a device pixel from where it was laid out
                assert!((da - y * scale).abs() <= 0.5 + 1e-3, "{y} at {scale}x");
            }
        }
        // a wider rect keeps its length to within a device pixel
        let (a, b) = on_pixels(10.3, 7.4, 2.);
        assert!(((b - a) - 7.4).abs() <= 0.5);
    }
}
