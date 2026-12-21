//! 独立单图对照窗：纯净画布 + 右上角微浮胶囊 / 平时置顶蓝点 + 窗口置顶。
//!
//! 入口：主图库卡片 / 外部仓库卡片 / 详情预览直接拖出主窗口自动打开，
//! 以及图库右键菜单、外部仓库右键菜单、详情顶栏按钮兜底直达。

use std::path::PathBuf;

use crate::PreviewAssetState;
use crate::api::ItemId;
use apple::CompareAppleState;

pub(crate) mod drag_out;
pub(crate) mod asset;
pub(crate) mod apple;
pub(crate) mod apple_ops;
pub(crate) mod logic;
mod open;
#[cfg(not(target_family = "wasm"))]
mod view;

pub(crate) use logic::*;
pub(crate) use open::window_center_global;
#[cfg(not(target_family = "wasm"))]
pub(crate) use view::{CompareWindowSpec, CompareWindowView};

/// 缩略图/静态首帧缺失时的统一状态：已确认失败返回 Missing，绝不永久停在 Loading。
pub(crate) fn compare_thumb_state(failed: bool, reason: &str) -> PreviewAssetState {
    if failed {
        PreviewAssetState::Missing(reason.to_string())
    } else {
        PreviewAssetState::Loading
    }
}

/// 对照窗静帧缩略图的两档加载计划：优先 1024，失败后按预算补发 512，双失败才定态 Missing。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CompareThumbPlan {
    Ready1024,
    Ready512,
    Request1024,
    Request512,
    Missing,
}

pub(crate) fn compare_thumb_plan(
    has_1024: bool,
    has_512: bool,
    failed_1024: bool,
    failed_512: bool,
) -> CompareThumbPlan {
    if has_1024 {
        CompareThumbPlan::Ready1024
    } else if has_512 {
        CompareThumbPlan::Ready512
    } else if !failed_1024 {
        CompareThumbPlan::Request1024
    } else if !failed_512 {
        CompareThumbPlan::Request512
    } else {
        CompareThumbPlan::Missing
    }
}

/// 对照窗对应的图片来源（用于图片路径异步就绪后回填与切库清理）。
#[derive(Clone, Debug)]
pub(crate) enum CompareSource {
    Gallery { id: ItemId, ext: String },
    Quiet { abs: PathBuf, needs_thumb: bool },
    Apple { local_id: String },
}

/// 一个已创建的对照窗登记项（只持有弱视图引用，用户关窗后自动失效）。
#[cfg(not(target_family = "wasm"))]
pub(crate) struct CompareWindowEntry {
    pub key: String,
    pub handle: gpui_kit::AnyWindowHandle,
    pub view: gpui_kit::WeakEntity<CompareWindowView>,
    pub source: CompareSource,
}

/// 主窗口持有的对照窗登记表。
#[derive(Default)]
pub(crate) struct CompareWindowRegistry {
    pub(crate) tracker: CompareOpenTracker,
    /// 对照窗 Apple/iCloud 独立加载状态（与主预览互不 cancel）。
    pub(crate) apple: CompareAppleState,
    #[cfg(not(target_family = "wasm"))]
    pub(crate) entries: Vec<CompareWindowEntry>,
}

impl CompareWindowRegistry {
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn prune(&mut self, cx: &gpui_kit::App) {
        let alive: Vec<_> = cx
            .windows()
            .into_iter()
            .map(|handle| handle.window_id())
            .collect();
        let mut removed = Vec::new();
        self.entries.retain(|entry| {
            let ok = entry.view.upgrade().is_some()
                && alive.contains(&entry.handle.window_id());
            if !ok {
                removed.push(entry.key.clone());
            }
            ok
        });
        for key in removed {
            self.tracker.release(&key);
            self.apple.forget(&key);
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui_compare_window_tests.rs"]
mod tests;
