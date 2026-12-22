//! 视频全旅程体验 UI 模块：
//! - `geometry`：16:9 / 9:16 / 21:9 全比例零黑边几何计算；
//! - `orb_state` / `orb_render`：右下角 38px 磨砂安静进度小球、悬停明细浮卡与跨页完成轻提示；
//! - `close_guard`：下载中关闭窗口温和拦截弹窗；
//! - `lightbox`：居中高清无黑边视频放大灯箱。

pub(crate) mod close_guard;
pub(crate) mod geometry;
pub(crate) mod inline_chrome;
pub(crate) mod labels;
pub(crate) mod lightbox;
pub(crate) mod offline_pill;
pub(crate) mod orb_render;
pub(crate) mod orb_state;
pub(crate) mod poster;
pub(crate) mod preview_stage;
pub(crate) mod task_ui;

#[allow(unused_imports)]
pub(crate) use geometry::{
    aspect_label, effective_aspect_ratio, fit_video_box, inline_video_box, lightbox_video_box,
    probe_poster_dimensions,
};
#[allow(unused_imports)]
pub(crate) use orb_state::{
    DownloadOrbState, DownloadOrbTask, DownloadOrbTaskStatus, OrbVisualPhase, QuietCompleteToast,
};

#[cfg(test)]
#[path = "../../../tests/unit/video_journey_tests.rs"]
mod tests;

/// devtools 构建下渲染一个透明矩形探针，按元素 id 记录真实逻辑像素 bounds。
#[cfg(feature = "devtools")]
pub(crate) fn dev_probe(id: &str) -> Option<gpui_kit::AnyElement> {
    use gpui_kit::IntoElement;
    Some(crate::devtools::named_rect_probe(id).into_any_element())
}

#[cfg(not(feature = "devtools"))]
pub(crate) fn dev_probe(_id: &str) -> Option<gpui_kit::AnyElement> {
    None
}
