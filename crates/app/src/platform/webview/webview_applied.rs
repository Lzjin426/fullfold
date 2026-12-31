//! 原生 WebView 已应用状态差分：只有原生调用成功后才提交。

use super::PageGeometry;

/// 已经下发给原生 WebView 的状态：避免每帧重复 `set_rect`/`set_visible`/几何下发。
#[derive(Clone, Debug, Default, PartialEq)]
#[doc(hidden)]
pub struct AppliedState {
    rect: Option<(i32, i32, u32, u32)>,
    scale: Option<u32>,
    visible: Option<bool>,
    page: Option<Option<PageGeometry>>,
}

impl AppliedState {
    /// 只计算本帧需要下发的尺寸 / 可见性动作，不提前推进"已应用"状态。
    /// 调用方必须在原生调用真正成功后分别调用 `commit_rect` / `commit_visible`。
    #[doc(hidden)]
    pub fn plan(&self, physical: (i32, i32, u32, u32), visible: bool) -> (bool, bool) {
        (self.rect != Some(physical), self.visible != Some(visible))
    }

    /// 缩放因子（以千分之一为单位的整数键）是否变化。
    #[doc(hidden)]
    pub fn plan_scale(&self, scale: f32) -> bool {
        self.scale != Some(scale_key(scale))
    }

    /// 原生 `set_rect` 成功后提交尺寸与缩放状态。
    #[doc(hidden)]
    pub fn commit_rect(&mut self, physical: (i32, i32, u32, u32)) {
        self.rect = Some(physical);
    }

    #[doc(hidden)]
    pub fn commit_scale(&mut self, scale: f32) {
        self.scale = Some(scale_key(scale));
    }

    /// 原生 `set_visible` 成功后提交可见性状态。
    #[doc(hidden)]
    pub fn commit_visible(&mut self, visible: bool) {
        self.visible = Some(visible);
    }

    /// 页面几何（视频页滚动裁剪）是否变化。
    #[doc(hidden)]
    pub fn plan_page(&self, page: Option<PageGeometry>) -> bool {
        self.page != Some(page)
    }

    #[doc(hidden)]
    pub fn commit_page(&mut self, page: Option<PageGeometry>) {
        self.page = Some(page);
    }

    /// 状态未知：下一次必须把尺寸、缩放、可见性与页面几何全部重新下发。
    #[doc(hidden)]
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    #[doc(hidden)]
    pub fn visible(&self) -> Option<bool> {
        self.visible
    }
}

fn scale_key(scale: f32) -> u32 {
    if scale.is_finite() && scale > 0.0 {
        (scale * 1000.0).round() as u32
    } else {
        1000
    }
}
