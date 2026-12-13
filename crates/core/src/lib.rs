//! Fullfold核心库。
//!
//! 不依赖任何界面代码，接口以 `docs/CORE-API.md` 为准。
//! 真相源只有图库目录里的 `item.json` 与原始图片；索引与缩略图随时可删可重建。

#![deny(missing_docs)]

mod api;
mod article;
mod backend;
mod capture;
mod index;
mod meta;
mod model;
mod palette;
pub mod quiet_gallery;
mod quiet_md;
mod render;
mod snapshot;
mod thumb;
mod util;
pub mod version;
pub mod video;

pub use api::*;
pub use article::{quiet_defuse_callout, quiet_sanitize_annotation, QuietXmlBlock};
pub use backend::Fullfold;
pub use util::{meta_dir, staging_dir};
