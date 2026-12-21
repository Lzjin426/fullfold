//! 本地实况照片（静态主图 + 伴生短视频）原位播放宿主门面（跨平台）。
//!
//! macOS 使用原生 `AVPlayer` + `AVPlayerLayer` 贴在静态图真实显示矩形上播放，
//! 无系统控制条、无黑框；Windows / Linux 为空桩（只保留静态主图 + Live 角标）。

/// 本地实况伴生视频宿主回传给 GPUI 主线程的事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LocalLiveViewEvent {
    /// 原生播放自然结束，回到静态主图。
    Ended { key: String, generation: u64 },
}

/// 当前平台是否支持本地实况照片原位播放（仅 macOS）。
pub(crate) const fn supported() -> bool {
    cfg!(target_os = "macos")
}

/// 实况原生视图几何键（父窗口坐标 + 圆角）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LiveFrameKey {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub radius: f64,
}

impl LiveFrameKey {
    pub(crate) fn new(x: f64, y: f64, w: f64, h: f64, radius: f64) -> Self {
        Self { x, y, w, h, radius }
    }
}

/// 单次 frame 同步需要下发的动作。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FrameApplyPlan {
    pub apply_view: bool,
    pub apply_layer: bool,
}

/// 按「容器几何 + 播放层代次」去重：同矩形重播 / 切换产生的新 AVPlayerLayer
/// 也必须拿到 frame，不能只按矩形 key 提前返回。
#[derive(Default)]
pub(crate) struct FrameApplyState {
    view: Option<LiveFrameKey>,
    layer: Option<(u64, LiveFrameKey)>,
}

impl FrameApplyState {
    pub(crate) fn reset(&mut self) {
        self.view = None;
        self.layer = None;
    }

    pub(crate) fn plan(
        &mut self,
        key: LiveFrameKey,
        layer_generation: u64,
        has_layer: bool,
    ) -> FrameApplyPlan {
        let apply_view = self.view != Some(key);
        if apply_view {
            self.view = Some(key);
        }
        let apply_layer = has_layer && self.layer != Some((layer_generation, key));
        if apply_layer {
            self.layer = Some((layer_generation, key));
        }
        FrameApplyPlan {
            apply_view,
            apply_layer,
        }
    }
}

#[cfg(target_os = "macos")]
#[path = "live_photo_macos.rs"]
mod imp;

#[cfg(not(target_os = "macos"))]
mod imp {
    use std::path::Path;

    use gpui_kit::Window;

    use super::LocalLiveViewEvent;

    /// 非 macOS 空桩：不挂载原生视图、不播放、不发事件。
    pub(crate) struct LocalLiveVideoView {
        events: async_channel::Receiver<LocalLiveViewEvent>,
        _tx: async_channel::Sender<LocalLiveViewEvent>,
    }

    impl LocalLiveVideoView {
        pub(crate) fn new() -> Self {
            let (tx, rx) = async_channel::unbounded();
            Self { events: rx, _tx: tx }
        }

        pub(crate) fn events(&self) -> async_channel::Receiver<LocalLiveViewEvent> {
            self.events.clone()
        }

        #[allow(clippy::too_many_arguments)]
        pub(crate) fn play(
            &mut self,
            _key: &str,
            _generation: u64,
            _path: &Path,
            _rect: (f32, f32, f32, f32),
            _radius: f32,
            _muted: bool,
            _volume: f32,
            _window: &Window,
        ) -> Result<(), String> {
            Err(crate::i18n::t("当前平台不支持实况照片播放").to_string())
        }

        pub(crate) fn sync(
            &mut self,
            _visible: bool,
            _rect: Option<(f32, f32, f32, f32)>,
            _radius: f32,
            _window: &Window,
        ) {
        }

        pub(crate) fn is_active(&self) -> bool {
            false
        }

        pub(crate) fn stop(&mut self) {}

        pub(crate) fn stop_if_current(&mut self, _key: &str, _generation: u64) -> bool {
            false
        }
    }
}

pub(crate) use imp::LocalLiveVideoView;
