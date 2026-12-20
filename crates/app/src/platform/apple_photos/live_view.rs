//! iCloud 实况照片原生播放宿主门面（跨平台）。
//!
//! macOS 挂载系统 `PHLivePhotoView` 原位播放 PhotoKit `PHLivePhoto`；
//! 其他平台为空桩（Apple 照片源本身仅 macOS 可用）。

/// 原生宿主回传给 GPUI 主线程的事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppleLiveViewEvent {
    /// PhotoKit 实况请求结束（就绪 / 仅云端 / 取消 / 失败）。
    Loaded {
        local_id: String,
        generation: u64,
        outcome: AppleLiveLoadOutcome,
    },
    /// 原生实况播放自然结束，回到静态主图。
    Ended { local_id: String, generation: u64 },
}

/// PhotoKit 实况请求结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppleLiveLoadOutcome {
    /// `PHLivePhoto` 已就绪并缓存在宿主内，等待 `play` 挂载播放。
    Ready,
    /// 云端资源当前不可取（离线等）。
    CloudOnly,
    /// 请求被取消或系统取消。
    Canceled,
    /// 其他读取失败。
    Failed(String),
}

#[cfg(target_os = "macos")]
mod imp {
    pub(crate) use super::super::macos_live_view::AppleLivePhotoView;
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use gpui_kit::Window;

    use super::AppleLiveViewEvent;

    /// 非 macOS 空桩：不挂载原生视图、不发任何事件。
    pub(crate) struct AppleLivePhotoView {
        events: async_channel::Receiver<AppleLiveViewEvent>,
        _tx: async_channel::Sender<AppleLiveViewEvent>,
    }

    impl AppleLivePhotoView {
        pub(crate) fn new() -> Self {
            let (tx, rx) = async_channel::unbounded();
            Self { events: rx, _tx: tx }
        }

        pub(crate) fn events(&self) -> async_channel::Receiver<AppleLiveViewEvent> {
            self.events.clone()
        }

        pub(crate) fn request(&mut self, _local_id: &str, _generation: u64, _max_dim_px: f64) -> bool {
            false
        }

        #[allow(clippy::too_many_arguments)]
        pub(crate) fn play(
            &mut self,
            _local_id: &str,
            _generation: u64,
            _rect: (f32, f32, f32, f32),
            _radius: f32,
            _muted: bool,
            _volume: f32,
            _window: &Window,
        ) -> bool {
            false
        }

        pub(crate) fn sync(
            &mut self,
            _visible: bool,
            _rect: Option<(f32, f32, f32, f32)>,
            _radius: f32,
            _window: &Window,
        ) {
        }

        pub(crate) fn stop(&mut self) {}
        pub(crate) fn stop_if_current(&mut self, _local_id: &str, _generation: u64) -> bool {
            false
        }
    }
}

pub(crate) use imp::AppleLivePhotoView;
