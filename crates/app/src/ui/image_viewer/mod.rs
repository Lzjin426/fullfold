//! 图片查看与预览交互单一真相源：`state` 纯状态机 + `canvas` 统一画布原语。

pub(crate) mod canvas;
pub(crate) mod state;
mod zoom_mode;

pub(crate) use canvas::{ImageViewerCanvas, ViewerAsset};
pub(crate) use state::*;
pub(crate) use zoom_mode::{
    ViewerZoomMode, pinch_zoom_factor, wheel_zoom_factor, wheel_zoom_factor_with_rate, zoom_label,
};
