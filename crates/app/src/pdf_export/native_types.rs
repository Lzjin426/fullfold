//! 原生 PDF 文档模型类型（跨平台纯逻辑，macOS 渲染与 Windows 单测共享）。

#[derive(Debug, Clone, Default)]
pub(crate) struct InlineSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
    pub highlight: Option<String>,
    pub math: bool,
    pub muted: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct NativeImage {
    pub key: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct FigureBlock {
    pub image: NativeImage,
    pub alt: String,
    pub portrait: bool,
    pub link: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct VideoCardBlock {
    pub poster: Option<NativeImage>,
    pub prefix: String,
    pub link: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ListBlock {
    pub ordered: bool,
    pub start: u64,
    pub items: Vec<ListItem>,
}

#[derive(Debug, Clone)]
pub(crate) struct ListItem {
    pub task: Option<bool>,
    pub blocks: Vec<ListItemBlock>,
}

#[derive(Debug, Clone)]
pub(crate) enum ListItemBlock {
    Paragraph(Vec<InlineSpan>),
    List(ListBlock),
    Figure(FigureBlock),
    Block(Box<NativeBlock>),
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TableBlock {
    pub head: Vec<Vec<Vec<InlineSpan>>>,
    pub rows: Vec<Vec<Vec<InlineSpan>>>,
}

#[derive(Debug, Clone)]
pub(crate) struct NoteBlock {
    pub label: String,
    pub text: String,
}

#[derive(Debug, Clone)]
pub(crate) struct SummaryItem {
    pub number: usize,
    pub label: String,
    pub quote: String,
    pub note: String,
    pub meta: String,
    pub color: String,
}

#[derive(Debug, Clone)]
pub(crate) struct SummaryBlock {
    pub domain: String,
    pub title: String,
    pub meta: String,
    pub items: Vec<SummaryItem>,
}

#[derive(Debug, Clone)]
pub(crate) enum NativeBlock {
    Eyebrow(String),
    Title(String),
    Meta(String),
    Note(NoteBlock),
    Heading { level: u8, text: String },
    Paragraph(Vec<InlineSpan>),
    BlockQuote(Vec<InlineSpan>),
    List(ListBlock),
    CodeBlock { lang: String, text: String },
    Figure(FigureBlock),
    VideoCard(VideoCardBlock),
    Table(TableBlock),
    HorizontalRule,
    MissingImage(String),
    PageBreak,
    Summary(SummaryBlock),
}

#[derive(Debug, Clone)]
pub(crate) struct NativeDocument {
    pub blocks: Vec<NativeBlock>,
    pub title: String,
    pub domain: String,
}

#[derive(Debug, Clone)]
pub(crate) enum HtmlPiece {
    Inline(Vec<InlineSpan>),
    Block(NativeBlock),
}
