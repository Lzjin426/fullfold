//! 原生 WebView 已应用状态差分：只有原生调用成功后才提交。

/// 已经下发给原生 WebView 的状态：避免每帧重复 `set_bounds`/`set_visible`/`set_clip_rects`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[doc(hidden)]
pub struct AppliedState {
    rect: Option<(i32, i32, u32, u32)>,
    visible: Option<bool>,
    /// 已下发的原生裁剪（物理像素、相对 WebView 左上角）；`None` 表示未裁剪。
    clip: Option<Option<Vec<(i32, i32, u32, u32)>>>,
}

impl AppliedState {
    /// 只计算本帧需要下发的尺寸 / 可见性动作，不提前推进"已应用"状态。
    /// 调用方必须在原生调用真正成功后分别调用 `commit_rect` / `commit_visible`。
    #[doc(hidden)]
    pub fn plan(&self, physical: (i32, i32, u32, u32), visible: bool) -> (bool, bool) {
        (self.rect != Some(physical), self.visible != Some(visible))
    }

    /// 原生 `set_rect` 成功后提交尺寸状态。
    #[doc(hidden)]
    pub fn commit_rect(&mut self, physical: (i32, i32, u32, u32)) {
        self.rect = Some(physical);
    }

    /// 原生 `set_visible` 成功后提交可见性状态。
    #[doc(hidden)]
    pub fn commit_visible(&mut self, visible: bool) {
        self.visible = Some(visible);
    }

    /// 只计算原生裁剪区域是否变化（`None` = 完整不裁剪；`Some(vec![])` = 完全隐藏）。
    #[doc(hidden)]
    pub fn plan_clip(&self, clip: Option<Vec<(i32, i32, u32, u32)>>) -> bool {
        self.clip.as_ref() != Some(&clip)
    }

    /// 原生 `set_clip_rects` 成功后提交裁剪状态。
    #[doc(hidden)]
    pub fn commit_clip(&mut self, clip: Option<Vec<(i32, i32, u32, u32)>>) {
        self.clip = Some(clip);
    }

    /// 状态未知：下一次必须把尺寸、可见性与裁剪全部重新下发。
    #[doc(hidden)]
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    #[doc(hidden)]
    pub fn visible(&self) -> Option<bool> {
        self.visible
    }
}

