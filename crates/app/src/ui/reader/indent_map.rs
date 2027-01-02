//! 阅读展示层偏移映射（首行缩进与行内 HTML 改写）：原文/展示偏移互换。

use super::*;
use super::image_resize::image_paragraph_image;

/// 多行结构化译文按块前导缩进逐行缩进（顶层块缩进为空时原样返回）。
fn indent_each_line(text: &str, indent: &str) -> String {
    if indent.is_empty() {
        return text.to_string();
    }
    text.lines()
        .map(|line| format!("{indent}{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------- 首行缩进与行内 HTML 改写（渲染层） ----------

/// 展示层编辑：把原文改写成展示串（首行缩进、sup/sub/kbd/small 载体化），
/// 原文（`clip.markdown`）与磁盘上的 content.md 一字不改；渲染/划词偏移经本表互换。
///
/// - 首行缩进：给每个正文段首插入 `U+3000 U+3000`（6 字节）；
/// - 行内标签：`<sup>x</sup>` 等改写成载体图片，长度随内容变化。
#[derive(Clone, Debug, Default)]
pub(crate) struct IndentMap {
    /// 按原文位置升序的编辑；源区间为空的是插入。
    edits: Vec<MapEdit>,
}

/// 一条展示层编辑：原文区间 → 展示区间。
#[derive(Clone, Debug, PartialEq, Eq)]
struct MapEdit {
    src: std::ops::Range<usize>,
    dst: std::ops::Range<usize>,
    /// 插入类编辑：恰落在插入点时与旧版一致映射到插入之后。
    insertion: bool,
    /// 是否是首行全角缩进（用于区分复制时需剥离的缩进空格与前置视频标签）。
    is_indent: bool,
}

/// 区间边界的方向：落入改写内部时，起点贴改写头、终点贴改写尾。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edge {
    Start,
    End,
}

impl IndentMap {
    /// 生成展示用 Markdown 与偏移表（无前置前缀）。
    pub(crate) fn build_display(orig: &str, indent: bool) -> (String, Self) {
        Self::build_display_with_prefix(orig, indent, "")
    }

    /// 生成展示用 Markdown 与偏移表，并在段首支持自动前置展示前缀（如旧单槽 `<video data-ff-id="v0">`）。
    /// 前置前缀作为偏移 0 处的非缩进插入记入偏移表，原文与划词高亮偏移一字不改。
    pub(crate) fn build_display_with_prefix(orig: &str, indent: bool, prefix: &str) -> (String, Self) {
        Self::build_display_with_prefix_and_leading(orig, indent, prefix, "")
    }

    /// `build_display_with_prefix` 的通用形态：额外在文档最前方插入一个独立块（如社交图集占位注释）。
    /// 前置前缀与前置块都作为偏移 `0..0` 插入记入偏移表，
    /// `to_display` / `to_source` 对原文任何位置的偏移仍保持 100% 零偏差。
    pub(crate) fn build_display_with_prefix_and_leading(
        orig: &str,
        indent: bool,
        prefix: &str,
        leading_block: &str,
    ) -> (String, Self) {
        Self::build_display_with_translations(orig, indent, prefix, leading_block, None)
    }

    /// 在展示层叠加译文块：`Bilingual` 在原文段后插入副色译文；`TranslationOnly`
    /// 用译文块替换原文段。偏移表继续映射原文偏移，保证高亮/批注锚点零错位。
    pub(crate) fn build_display_with_translations(
        orig: &str,
        indent: bool,
        prefix: &str,
        leading_block: &str,
        translation: Option<&super::translation_blocks::TranslationDisplayInput<'_>>,
    ) -> (String, Self) {
        Self::build_display_with_all(orig, indent, prefix, leading_block, translation, None)
    }

    /// AI 对话展示层：隐藏轮次/角色小标、提问包成柔和块、思考块压成折叠 details；可叠加译文块。
    pub(crate) fn build_display_with_chat_translation(
        orig: &str,
        indent: bool,
        prefix: &str,
        leading_block: &str,
        translation: Option<&super::translation_blocks::TranslationDisplayInput<'_>>,
        chat: Option<&crate::ui::reader_chat::ChatDisplayPlan>,
    ) -> (String, Self) {
        Self::build_display_with_all(orig, indent, prefix, leading_block, translation, chat)
    }

    fn build_display_with_all(
        orig: &str,
        indent: bool,
        prefix: &str,
        leading_block: &str,
        translation: Option<&super::translation_blocks::TranslationDisplayInput<'_>>,
        chat: Option<&crate::ui::reader_chat::ChatDisplayPlan>,
    ) -> (String, Self) {
        // 连续视频只保留首块，后续块替换为隐藏注释（零高度、无段距）；
        // 行内标签重写若落在被隐藏块内则放弃，避免覆盖隐藏注释。
        let mut rewrites = super::hidden_blocks::hidden_group_rewrites(orig);
        for rewrite in crate::ui::reader_inline_html::inline_html_rewrites(orig) {
            let overlaps = rewrites
                .iter()
                .any(|hidden| super::hidden_blocks::ranges_overlap(&hidden.src, &rewrite.src));
            if !overlaps {
                rewrites.push(rewrite);
            }
        }
        if let Some(plan) = chat {
            for rewrite in &plan.rewrites {
                let overlaps = rewrites
                    .iter()
                    .any(|r| super::hidden_blocks::ranges_overlap(&r.src, &rewrite.src));
                if !overlaps {
                    rewrites.push(rewrite.clone());
                }
            }
        }
        let points = if indent {
            body_paragraph_starts(orig)
        } else {
            Vec::new()
        };
        enum TrEv {
            Insert(String),
            Rewrite { start: usize, end: usize, replacement: String },
        }
        let mut tr_events: Vec<(usize, u8, TrEv)> = Vec::new();
        if let Some(tr) = translation {
            if tr.mode != fullfold_core::translate::TranslationMode::Original {
                use fullfold_core::translate::{
                    render_block_markdown, render_block_markdown_for_bilingual, BlockKind,
                    TranslationMode,
                };
                for block in tr.blocks.iter().filter(|b| b.translatable) {
                    if block.start >= block.end || block.end > orig.len() {
                        continue;
                    }
                    let structured = matches!(
                        block.kind,
                        BlockKind::Table | BlockKind::List | BlockKind::Blockquote
                    );
                    let unit_id = block
                        .units
                        .iter()
                        .find(|u| u.translatable)
                        .map(|u| u.id.clone())
                        .unwrap_or_else(|| block.id.clone());
                    match block.kind {
                        BlockKind::Heading => {
                            let translated = tr
                                .translations
                                .get(&unit_id)
                                .or_else(|| tr.translations.get(&block.id))
                                .map(|s| s.trim())
                                .filter(|s| !s.is_empty());
                            let failed = tr.failed.contains_key(&unit_id)
                                || tr.failed.contains_key(&block.id);
                            let marker = translated
                                .map(|text| {
                                    super::translation_blocks::translation_marker(&unit_id, text)
                                })
                                .unwrap_or_else(|| {
                                    super::translation_blocks::translation_error_marker(&unit_id)
                                });
                            let follow_indent = block.continuation_indent();
                            match tr.mode {
                                TranslationMode::Original => {}
                                TranslationMode::Bilingual => {
                                    if translated.is_some() || failed {
                                        tr_events.push((
                                            block.end,
                                            5,
                                            TrEv::Insert(format!(
                                                "\n{follow_indent}{marker}\n"
                                            )),
                                        ));
                                    }
                                }
                                TranslationMode::TranslationOnly => {
                                    if let Some(text) = translated {
                                        // 仅译文标题保持原级别与目录；内嵌不可见注释保留块 ID 映射。
                                        let hashes = "#".repeat(
                                            block.heading_level.clamp(1, 6) as usize,
                                        );
                                        let inline_id = super::translation_blocks::translation_marker(
                                            &unit_id, " ",
                                        );
                                        tr_events.push((
                                            block.start,
                                            2,
                                            TrEv::Rewrite {
                                                start: block.start,
                                                end: block.end,
                                                replacement: format!(
                                                    "{}{} {} {}\n",
                                                    block.indent_prefix, hashes, text, inline_id
                                                ),
                                            },
                                        ));
                                    } else if failed {
                                        tr_events.push((
                                            block.end,
                                            5,
                                            TrEv::Insert(format!(
                                                "\n{follow_indent}{marker}\n"
                                            )),
                                        ));
                                    }
                                }
                            }
                        }
                        _ if structured => {
                            // 列表双语：按项就地插入译文/失败标记（续行缩进保持在列表项内），
                            // 保持列表容器/项数与后文目录 block_ix 不漂移。
                            if block.kind == BlockKind::List
                                && tr.mode == TranslationMode::Bilingual
                            {
                                let raw_block =
                                    orig.get(block.start..block.end).unwrap_or("");
                                let mut abs = block.start;
                                let mut item_ix = 0usize;
                                for line in raw_block.split_inclusive('\n') {
                                    let line_no_nl = line.trim_end_matches(['\r', '\n']);
                                    if fullfold_core::translate::structure::parse_list_item_line(
                                        line_no_nl,
                                    )
                                    .is_some()
                                    {
                                        let meta = block
                                            .list
                                            .as_ref()
                                            .and_then(|l| l.items.get(item_ix));
                                        item_ix += 1;
                                        if let Some(meta) = meta
                                            && let Some(uid) = meta.unit_id.as_deref()
                                        {
                                            let translated = tr
                                                .translations
                                                .get(uid)
                                                .map(|s| s.trim())
                                                .filter(|s| !s.is_empty());
                                            let failed = tr.failed.contains_key(uid);
                                            if translated.is_some() || failed {
                                                let marker = translated
                                                    .map(|text| {
                                                        super::translation_blocks::translation_marker(
                                                            uid, text,
                                                        )
                                                    })
                                                    .unwrap_or_else(|| {
                                                        super::translation_blocks::translation_error_marker(
                                                            uid,
                                                        )
                                                    });
                                                let cont = fullfold_core::translate::continuation_indent_for_line(
                                                    line_no_nl,
                                                );
                                                let line_end = abs + line.len();
                                                tr_events.push((
                                                    line_end,
                                                    5,
                                                    TrEv::Insert(format!(
                                                        "\n{cont}{marker}\n"
                                                    )),
                                                ));
                                            }
                                        }
                                    }
                                    abs += line.len();
                                }
                                continue;
                            }
                            let has_translated = block.units.iter().any(|u| {
                                u.translatable
                                    && tr
                                        .translations
                                        .get(&u.id)
                                        .is_some_and(|s| !s.trim().is_empty())
                            });
                            let failed_units: Vec<String> = block
                                .units
                                .iter()
                                .filter(|u| u.translatable && tr.failed.contains_key(&u.id))
                                .map(|u| u.id.clone())
                                .collect();
                            if !has_translated && failed_units.is_empty() {
                                continue;
                            }
                            let translated_md = if has_translated {
                                if tr.mode == TranslationMode::Bilingual {
                                    render_block_markdown_for_bilingual(block, tr.translations)
                                } else {
                                    render_block_markdown(block, tr.translations)
                                }
                            } else {
                                None
                            };
                            let error_markers: Vec<String> = failed_units
                                .iter()
                                .map(|id| {
                                    super::translation_blocks::translation_error_marker(id)
                                })
                                .collect();
                            let follow_indent = block.continuation_indent();
                            match tr.mode {
                                TranslationMode::Original => {}
                                TranslationMode::Bilingual => {
                                    let mut ins = String::new();
                                    if let Some(md) = translated_md.as_deref() {
                                        ins.push('\n');
                                        ins.push_str(&indent_each_line(
                                            md,
                                            &block.indent_prefix,
                                        ));
                                        ins.push('\n');
                                    }
                                    for m in &error_markers {
                                        ins.push_str(&format!(
                                            "\n{follow_indent}{m}\n"
                                        ));
                                    }
                                    if !ins.is_empty() {
                                        tr_events.push((block.end, 5, TrEv::Insert(ins)));
                                    }
                                }
                                TranslationMode::TranslationOnly => {
                                    if let Some(md) = translated_md {
                                        let mut replacement = md;
                                        for m in &error_markers {
                                            replacement.push('\n');
                                            replacement.push_str(&block.indent_prefix);
                                            replacement.push_str(m);
                                        }
                                        replacement.push('\n');
                                        tr_events.push((
                                            block.start,
                                            2,
                                            TrEv::Rewrite {
                                                start: block.start,
                                                end: block.end,
                                                replacement,
                                            },
                                        ));
                                    } else {
                                        for m in &error_markers {
                                            tr_events.push((
                                                block.end,
                                                5,
                                                TrEv::Insert(format!(
                                                    "\n{follow_indent}{m}\n"
                                                )),
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                        _ => {
                            let translated = tr
                                .translations
                                .get(&unit_id)
                                .or_else(|| tr.translations.get(&block.id))
                                .map(|s| s.trim())
                                .filter(|s| !s.is_empty());
                            let failed = tr.failed.contains_key(&unit_id)
                                || tr.failed.contains_key(&block.id);
                            let marker = translated
                                .map(|text| {
                                    super::translation_blocks::translation_marker(&unit_id, text)
                                })
                                .unwrap_or_else(|| {
                                    super::translation_blocks::translation_error_marker(&unit_id)
                                });
                            // 译文/失败标记必须落在原块的列表缩进上下文里：列表项对齐内容列，
                            // 列表内子块沿用首行前导空白，避免第 0 列注释提前关闭列表把
                            // 后续 Tab/4 空格缩进子块解析成 IndentedCodeBlock。
                            let follow_indent = block.continuation_indent();
                            let replace_prefix = block.replacement_prefix();
                            match tr.mode {
                                TranslationMode::Original => {}
                                TranslationMode::Bilingual => {
                                    if translated.is_some() || failed {
                                        tr_events.push((
                                            block.end,
                                            5,
                                            TrEv::Insert(format!(
                                                "\n{follow_indent}{marker}\n"
                                            )),
                                        ));
                                    }
                                }
                                TranslationMode::TranslationOnly => {
                                    if let Some(text) = translated {
                                        // 含行内图片的段落直接以 Markdown 还原（主 TextView 渲染图片），
                                        // 避免译文插件只提取 alt 文本造成图片消失。
                                        let raw_block = orig.get(block.start..block.end).unwrap_or("");
                                        let replacement = if raw_block.contains("![") {
                                            let inline_id = super::translation_blocks::translation_marker(
                                                &unit_id, " ",
                                            );
                                            format!(
                                                "{replace_prefix}{text} {inline_id}\n"
                                            )
                                        } else {
                                            format!("{replace_prefix}{marker}\n")
                                        };
                                        // 列表项仅译文替换保留原列表标记，后续缩进子块不失去列表续行身份。
                                        tr_events.push((
                                            block.start,
                                            2,
                                            TrEv::Rewrite {
                                                start: block.start,
                                                end: block.end,
                                                replacement,
                                            },
                                        ));
                                    } else if failed {
                                        tr_events.push((
                                            block.end,
                                            5,
                                            TrEv::Insert(format!(
                                                "\n{follow_indent}{marker}\n"
                                            )),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let chat_inserts = chat.map(|plan| plan.inserts.as_slice()).unwrap_or(&[]);
        if prefix.is_empty()
            && leading_block.is_empty()
            && rewrites.is_empty()
            && points.is_empty()
            && tr_events.is_empty()
            && chat_inserts.is_empty()
        {
            return (orig.to_string(), Self::default());
        }
        // 事件按原文位置合并：同一位置先插前置图集块、再插视频前缀、再译文替换、
        // 再插缩进、再换行内标签、最后插译文块。
        enum Ev<'a> {
            Prefix(&'a str),
            Leading(&'a str),
            TrRewrite { start: usize, end: usize, replacement: String },
            Indent(usize),
            Rewrite(&'a crate::ui::reader_inline_html::InlineHtmlRewrite),
            TrInsert(String),
            ChatInsert(String),
        }
        let mut events: Vec<(usize, u8, Ev)> = Vec::with_capacity(
            points.len()
                + rewrites.len()
                + tr_events.len()
                + usize::from(!prefix.is_empty())
                + usize::from(!leading_block.is_empty()),
        );
        if !leading_block.is_empty() {
            events.push((0, 0, Ev::Leading(leading_block)));
        }
        if !prefix.is_empty() {
            events.push((0, 1, Ev::Prefix(prefix)));
        }
        for (pos, order, ev) in tr_events {
            match ev {
                TrEv::Insert(text) => events.push((pos, order, Ev::TrInsert(text))),
                TrEv::Rewrite { start, end, replacement } => {
                    events.push((pos, order, Ev::TrRewrite { start, end, replacement }))
                }
            }
        }
        for p in points {
            events.push((p, 3, Ev::Indent(p)));
        }
        for r in &rewrites {
            events.push((r.src.start, 4, Ev::Rewrite(r)));
        }
        for (pos, text) in chat_inserts {
            if *pos <= orig.len() {
                events.push((*pos, 2, Ev::ChatInsert(text.clone())));
            }
        }
        events.sort_by_key(|(pos, order, _)| (*pos, *order));

        let mut out = String::with_capacity(
            orig.len() + prefix.len() + leading_block.len() + 128,
        );
        let mut last = 0usize;
        let mut edits = Vec::with_capacity(events.len());
        for (pos, _, ev) in events {
            match ev {
                Ev::Prefix(pref) => {
                    let dst_start = out.len();
                    out.push_str(pref);
                    edits.push(MapEdit {
                        src: 0..0,
                        dst: dst_start..out.len(),
                        insertion: true,
                        is_indent: false,
                    });
                }
                Ev::Leading(block) => {
                    let dst_start = out.len();
                    out.push_str(block);
                    edits.push(MapEdit {
                        src: 0..0,
                        dst: dst_start..out.len(),
                        insertion: true,
                        is_indent: false,
                    });
                }
                Ev::Indent(p) => {
                    if p < last || p > orig.len() {
                        continue;
                    }
                    out.push_str(&orig[last..p]);
                    let dst_start = out.len();
                    out.push_str("　　");
                    edits.push(MapEdit {
                        src: p..p,
                        dst: dst_start..out.len(),
                        insertion: true,
                        is_indent: true,
                    });
                    last = p;
                }
                Ev::Rewrite(r) => {
                    if r.src.start < last || r.src.end > orig.len() {
                        continue;
                    }
                    out.push_str(&orig[last..r.src.start]);
                    let dst_start = out.len();
                    out.push_str(&r.replacement);
                    edits.push(MapEdit {
                        src: r.src.clone(),
                        dst: dst_start..out.len(),
                        insertion: false,
                        is_indent: false,
                    });
                    last = r.src.end;
                }
                Ev::TrRewrite { start, end, replacement } => {
                    if start < last || end > orig.len() {
                        continue;
                    }
                    out.push_str(&orig[last..start]);
                    let dst_start = out.len();
                    out.push_str(&replacement);
                    edits.push(MapEdit {
                        src: start..end,
                        dst: dst_start..out.len(),
                        insertion: false,
                        is_indent: false,
                    });
                    last = end;
                }
                Ev::TrInsert(text) | Ev::ChatInsert(text) => {
                    if pos < last || pos > orig.len() {
                        continue;
                    }
                    out.push_str(&orig[last..pos]);
                    let dst_start = out.len();
                    out.push_str(&text);
                    edits.push(MapEdit {
                        src: pos..pos,
                        dst: dst_start..out.len(),
                        insertion: true,
                        is_indent: false,
                    });
                    last = pos;
                }
            }
        }
        out.push_str(&orig[last..]);
        (out, Self { edits })
    }

    /// 是否存在首行缩进插入（复制时据此剥离行首全角空格）。
    pub(crate) fn has_indent(&self) -> bool {
        self.edits.iter().any(|e| e.is_indent)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }

    /// 原文偏移 → 展示偏移。边界恰好落在段首时映射到缩进之后，避免高亮盖住空白。
    pub(crate) fn to_display(&self, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
        self.map_point(range.start, Edge::Start)..self.map_point(range.end, Edge::End)
    }

    fn map_point(&self, at: usize, edge: Edge) -> usize {
        let mut delta: isize = 0;
        for e in &self.edits {
            if e.insertion {
                if at >= e.src.start {
                    delta += e.dst.len() as isize;
                    continue;
                }
                break;
            }
            if at >= e.src.end {
                delta += e.dst.len() as isize - (e.src.end - e.src.start) as isize;
                continue;
            }
            if at > e.src.start {
                return match edge {
                    Edge::Start => e.dst.start,
                    Edge::End => e.dst.end,
                };
            }
            break;
        }
        (at as isize + delta).max(0) as usize
    }

    /// 展示偏移 → 原文偏移。落在缩进空格内部的边界夹回段落起点。
    pub(crate) fn to_source(&self, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
        let start = self.unmap_point(range.start, Edge::Start);
        let end = self.unmap_point(range.end, Edge::End);
        // 空选区恰好落在隐藏段处时，两端会贴住不同边界。
        start..end.max(start)
    }

    fn unmap_point(&self, at: usize, edge: Edge) -> usize {
        let mut shift: isize = 0;
        for e in &self.edits {
            // 隐去的内容没有展示宽度；选区起点贴隐藏段之后，终点贴隐藏段之前。
            if at < e.dst.start
                || (at == e.dst.start && (edge == Edge::End || !e.dst.is_empty()))
            {
                break;
            }
            if at < e.dst.end {
                if e.insertion {
                    return e.src.start;
                }
                return match edge {
                    Edge::Start => e.src.start,
                    Edge::End => e.src.end,
                };
            }
            shift += e.src.len() as isize - (e.dst.end - e.dst.start) as isize;
        }
        (at as isize + shift).max(0) as usize
    }
}

/// 顶层正文段落（排除标题、列表、代码块与纯图片段落）的起始偏移。
pub(super) fn body_paragraph_starts(markdown: &str) -> Vec<usize> {
    use gpui_kit::component::text::markdown_ast::Node;
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(markdown, &options)
    }))
    .ok()
    .and_then(|result| result.ok());
    let Some(Node::Root(root)) = parsed else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for node in &root.children {
        let Node::Paragraph(paragraph) = node else {
            continue;
        };
        if image_paragraph_image(paragraph).is_some() {
            continue;
        }
        // 文末话题/标签行不参与首行缩进。
        let mut plain = String::new();
        let all_text = paragraph.children.iter().all(|child| {
            if let Node::Text(text) = child {
                plain.push_str(&text.value);
                true
            } else {
                false
            }
        });
        // 标题下方轻元信息行与关键词行同样不参与首行缩进（含斜体/加粗包装）。
        if let Some(inline_plain) = super::source_info::paragraph_inline_text(node)
            && (super::source_info::is_meta_line_text(&inline_plain)
                || super::source_info::parse_keywords_line(&inline_plain).is_some())
        {
            continue;
        }
        if all_text
            && super::reader_style::is_tag_line_text(&plain)
            && node
                .position()
                .is_some_and(|pos| markdown.get(pos.end.offset..).is_some_and(|rest| rest.trim().is_empty()))
        {
            continue;
        }
        if let Some(pos) = node.position() {
            out.push(pos.start.offset);
        }
    }
    out
}
