//! 文章头部块标记：把标题 / 元信息 / 提示条并入正文 `TextView` 的同一滚动流。
//!
//! 占位注释作为展示用 Markdown 的首个 HTML 块（经 `IndentMap` 以偏移 `0..0`
//! 插入记录），原文、划词高亮、目录与查找偏移保持零偏差；渲染时由插件认领并
//! 调用 `AppView::render_article_head`，滚动容器由 `TextView` 虚拟列表天然承担。

use gpui_kit::component::text::{
    MarkdownNode, MarkdownParseContext, MarkdownPlugin, markdown_ast,
};

use super::*;

/// 头部占位注释正文（单行独立 HTML 块）。
pub(crate) const READER_HEAD_COMMENT: &str = "<!--fullfold-reader-head-->";
/// 插入展示 Markdown 最前方的块标记（注释后留空行保证独立成块）。
pub(crate) const READER_HEAD_MARKER: &str = "<!--fullfold-reader-head-->\n\n";
/// 自定义块注册名。
pub(crate) const READER_HEAD_NAME: &str = "fullfold-reader-head";

/// 占位注释是否为本模块的头部块。
pub(crate) fn is_reader_head_comment(raw: &str) -> bool {
    raw.trim() == READER_HEAD_COMMENT
}

/// 纯净阅读 TextView 是否在展示 Markdown 最前插入头部占位块。
/// 模板正文由模板滚动容器自带头部，不走 TextView，因此不插占位块。
pub(crate) fn include_reader_head(item: &Item) -> bool {
    item.template.is_none() && matches!(item.kind, ItemKind::Article | ItemKind::Video)
}

/// 领首社交图集块在 TextView 虚拟列表中的块下标：头部块固定占块 0，图集块紧随
/// 其后为块 1；没有头部占位块时图集块就是块 0。`layout` 与 `image_focus` 共用。
pub(crate) fn deck_block_index(include_head: bool) -> usize {
    usize::from(include_head)
}

/// 组装展示 Markdown 最前方的块：头部标记在前，社交图集占位在后。
/// 头部必须第一个出现才能随正文顶部滚出视口。
pub(crate) fn leading_block_for_item(include_head: bool, deck_marker: &str) -> String {
    match (include_head, deck_marker.is_empty()) {
        (true, true) => READER_HEAD_MARKER.to_string(),
        (true, false) => format!("{READER_HEAD_MARKER}{deck_marker}"),
        (false, _) => deck_marker.to_string(),
    }
}

/// 与 `Context::listener` 同语义，但由弱引用在事件回调内更新 `AppView`：
/// 插件 `render` 只能只读当前 `AppView`，绝不在子视图渲染期反向 `update` 父实体
/// （否则每帧标脏父实体形成永久重绘回路）。
pub(crate) fn reader_head_listener<E: ?Sized + 'static>(
    weak: WeakEntity<AppView>,
    listener: impl Fn(&mut AppView, &E, &mut Window, &mut Context<AppView>) + 'static,
) -> impl Fn(&E, &mut Window, &mut App) + 'static {
    move |event: &E, window: &mut Window, cx: &mut App| {
        let _ = weak.update(cx, |view, cx| listener(view, event, window, cx));
    }
}

/// 插件内嵌控件的悬停刷新：先跑业务回调（更新 hover 数值 / 提示状态），再唤醒
/// 正文 `TextViewState` 的渲染缓存，避免提示条按钮悬停态冻结在旧帧。
pub(crate) fn reader_head_hover_listener(
    weak: WeakEntity<AppView>,
    listener: impl Fn(&mut AppView, &bool, &mut Window, &mut Context<AppView>) + 'static,
) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
    move |hovered: &bool, window: &mut Window, cx: &mut App| {
        let _ = weak.update(cx, |view, cx| {
            listener(view, hovered, window, cx);
            view.notify_reader_text_view(cx);
        });
    }
}

#[derive(Clone, Copy)]
struct ReaderHeadNode;

/// 认领 `READER_HEAD_COMMENT` 的块插件：在正文滚动流首块渲染文章头部。
pub(crate) struct ReaderHeadPlugin {
    weak: WeakEntity<AppView>,
}

impl ReaderHeadPlugin {
    pub(crate) fn new(weak: WeakEntity<AppView>) -> Self {
        Self { weak }
    }
}

impl MarkdownPlugin for ReaderHeadPlugin {
    fn name(&self) -> &str {
        READER_HEAD_NAME
    }

    fn is_block(&self) -> bool {
        true
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::Html(html) = node else {
            return None;
        };
        if !is_reader_head_comment(&html.value) {
            return None;
        }
        Some(
            MarkdownNode::new(READER_HEAD_NAME, ReaderHeadNode)
                .text("")
                .markdown(cx.node_source(node).unwrap_or_default()),
        )
    }

    fn render(&self, node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        if node.data::<ReaderHeadNode>().is_none() {
            return div().into_any_element();
        }
        let Some(entity) = self.weak.upgrade() else {
            return div().into_any_element();
        };
        let app = entity.read(cx);
        let Some(item) = app
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.item.clone())
        else {
            return div().into_any_element();
        };
        app.render_article_head(&item, self.weak.clone())
            .into_any_element()
    }
}
