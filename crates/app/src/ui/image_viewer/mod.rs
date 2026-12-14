//! 图片查看与预览交互单一真相源：`state` 纯状态机 + `canvas` 统一画布原语。

pub(crate) mod canvas;
pub(crate) mod state;

pub(crate) use canvas::{ImageViewerCanvas, ViewerAsset};
pub(crate) use state::*;
