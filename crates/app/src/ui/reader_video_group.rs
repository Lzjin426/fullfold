//! 连续原位视频块分组：首块渲染整组纵向排列（间距 12px），后续块零高度占位。

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use gpui_kit::component::text::{
    MarkdownNode, MarkdownParseContext, MarkdownPlugin, markdown_ast,
};
use gpui_kit::component::v_flex;
use gpui_kit::*;

use super::reader_video::{
    VideoBlockData, VideoBlockPlugin, VIDEO_BLOCK_NAME, parse_video_block_node,
};

pub(crate) const VIDEO_GROUP_NAME: &str = "fullfold-video-group";
/// 连续多个视频的纵向间距。
pub(crate) const VIDEO_GROUP_GAP_PX: f32 = 12.0;

#[derive(Clone)]
enum VideoGroupNode {
    Run(Arc<Vec<VideoBlockData>>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct GroupKey {
    len: usize,
    offset: usize,
    sample: u64,
}

fn source_key(source: &str, offset: usize) -> GroupKey {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.len().hash(&mut hasher);
    let bytes = source.as_bytes();
    let take = bytes.len().min(64);
    bytes[..take].hash(&mut hasher);
    bytes[bytes.len() - take..].hash(&mut hasher);
    GroupKey {
        len: source.len(),
        offset,
        sample: hasher.finish(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum VideoRunClaim {
    Run(Vec<VideoBlockData>),
}

/// 解析展示源串（后续连续视频可能是隐藏注释或原始视频节点），把首个视频节点登记为整组。
pub(crate) fn build_video_run_index(source: &str) -> HashMap<usize, VideoRunClaim> {
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(source, &options)
    }))
    .ok()
    .and_then(|result| result.ok());
    let Some(markdown_ast::Node::Root(root)) = parsed else {
        return HashMap::new();
    };
    let mut claims = HashMap::new();
    let nodes = &root.children;
    let mut i = 0usize;
    while i < nodes.len() {
        let Some(first) = parse_video_block_node(&nodes[i]) else {
            i += 1;
            continue;
        };
        let Some(position) = nodes[i].position() else {
            i += 1;
            continue;
        };
        let mut run = vec![first];
        let mut j = i + 1;
        while j < nodes.len() {
            let hidden = match &nodes[j] {
                markdown_ast::Node::Html(html) => {
                    super::reader_pane::hidden_blocks::parse_hidden_video_comment(&html.value)
                }
                _ => None,
            };
            let Some(video) = hidden.or_else(|| parse_video_block_node(&nodes[j])) else {
                break;
            };
            run.push(video);
            j += 1;
        }
        if run.len() >= 2 {
            claims.insert(position.start.offset, VideoRunClaim::Run(run));
        }
        i = j.max(i + 1);
    }
    claims
}

struct VideoRunCache {
    key: GroupKey,
    claims: HashMap<usize, VideoRunClaim>,
}

/// 连续视频分组插件（注册在 `VideoBlockPlugin` 之前）。
pub(crate) struct VideoGroupPlugin {
    inner: VideoBlockPlugin,
    cache: Mutex<Option<VideoRunCache>>,
}

impl VideoGroupPlugin {
    pub(crate) fn new(weak: WeakEntity<crate::AppView>, content_w: f32) -> Self {
        Self {
            inner: VideoBlockPlugin::for_group(weak, content_w),
            cache: Mutex::new(None),
        }
    }

    fn claim(&self, source: &str, offset: usize, start: usize) -> Option<VideoRunClaim> {
        let key = GroupKey {
            offset,
            ..source_key(source, offset)
        };
        let mut guard = self.cache.lock().ok()?;
        if guard.as_ref().is_none_or(|cache| cache.key != key) {
            *guard = Some(VideoRunCache {
                key,
                claims: build_video_run_index(source),
            });
        }
        guard.as_ref()?.claims.get(&start).cloned()
    }
}

impl MarkdownPlugin for VideoGroupPlugin {
    fn name(&self) -> &str {
        VIDEO_GROUP_NAME
    }

    fn is_block(&self) -> bool {
        true
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let start = node.position()?.start.offset;
        let VideoRunClaim::Run(run) = self.claim(cx.source(), cx.offset(), start)?;
        let source = cx.node_source(node).unwrap_or_default().to_string();
        Some(
            MarkdownNode::new(VIDEO_GROUP_NAME, VideoGroupNode::Run(Arc::new(run)))
                .text(crate::i18n::t("[视频]").to_string())
                .markdown(source),
        )
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(VideoGroupNode::Run(run)) = node.data::<VideoGroupNode>() else {
            return div().into_any_element();
        };
        let mut group = v_flex()
            .w_full()
            .items_center()
            .gap(px(VIDEO_GROUP_GAP_PX));
        for video in run.iter() {
            let child = MarkdownNode::new(VIDEO_BLOCK_NAME, video.clone())
                .text(crate::i18n::t("[视频]").to_string())
                .markdown("");
            group = group.child(self.inner.render(&child, window, cx).into_any_element());
        }
        group.into_any_element()
    }
}
