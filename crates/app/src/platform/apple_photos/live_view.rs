//! 实况照片原生播放宿主门面（跨平台）。
//!
//! macOS：
//! - iCloud 外部库：系统 `PHLivePhotoView` 原位播放 PhotoKit `PHLivePhoto`；
//! - 本地图片 + 伴生 MOV：原生 `AVPlayerLayer` 原位播放（`platform::live_photo`）。
//! 其他平台统一为空桩（只保留静态主图 + Live 角标）。

use std::path::Path;

use gpui_kit::Window;

use crate::platform::live_photo::{LocalLiveViewEvent, LocalLiveVideoView};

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
mod photo_imp {
    pub(crate) use super::super::super::macos_live_view::AppleLivePhotoView;
}

#[cfg(not(target_os = "macos"))]
mod photo_imp {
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

/// 统一实况宿主：PhotoKit 外部库实况 + 本地伴生短视频实况。
pub(crate) struct AppleLivePhotoView {
    photo: photo_imp::AppleLivePhotoView,
    local: LocalLiveVideoView,
}

impl AppleLivePhotoView {
    pub(crate) fn new() -> Self {
        Self {
            photo: photo_imp::AppleLivePhotoView::new(),
            local: LocalLiveVideoView::new(),
        }
    }

    pub(crate) fn events(&self) -> async_channel::Receiver<AppleLiveViewEvent> {
        self.photo.events()
    }

    pub(crate) fn local_events(&self) -> async_channel::Receiver<LocalLiveViewEvent> {
        self.local.events()
    }

    pub(crate) fn request(&mut self, local_id: &str, generation: u64, max_dim_px: f64) -> bool {
        self.photo.request(local_id, generation, max_dim_px)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn play(
        &mut self,
        local_id: &str,
        generation: u64,
        rect: (f32, f32, f32, f32),
        radius: f32,
        muted: bool,
        volume: f32,
        window: &Window,
    ) -> bool {
        self.photo
            .play(local_id, generation, rect, radius, muted, volume, window)
    }

    pub(crate) fn sync(
        &mut self,
        visible: bool,
        rect: Option<(f32, f32, f32, f32)>,
        radius: f32,
        window: &Window,
    ) {
        self.photo.sync(visible, rect, radius, window);
    }

    /// 本地实况伴生视频原位播放（macOS 原生 AVPlayer 层；其他平台返回错误）。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn local_play(
        &mut self,
        key: &str,
        generation: u64,
        path: &Path,
        rect: (f32, f32, f32, f32),
        radius: f32,
        muted: bool,
        volume: f32,
        window: &Window,
    ) -> Result<(), String> {
        self.local
            .play(key, generation, path, rect, radius, muted, volume, window)
    }

    pub(crate) fn local_sync(
        &mut self,
        visible: bool,
        rect: Option<(f32, f32, f32, f32)>,
        radius: f32,
        window: &Window,
    ) {
        self.local.sync(visible, rect, radius, window);
    }

    pub(crate) fn local_is_active(&self) -> bool {
        self.local.is_active()
    }

    pub(crate) fn local_stop(&mut self) {
        self.local.stop();
    }

    pub(crate) fn local_stop_if_current(&mut self, key: &str, generation: u64) -> bool {
        self.local.stop_if_current(key, generation)
    }

    /// 停止全部实况播放（切图 / 关窗 / 失焦 / 切库统一入口）。
    pub(crate) fn stop(&mut self) {
        self.photo.stop();
        self.local.stop();
    }

    pub(crate) fn stop_if_current(&mut self, local_id: &str, generation: u64) -> bool {
        self.photo.stop_if_current(local_id, generation)
    }
}
