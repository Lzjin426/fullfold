//! macOS 实况照片播放宿主：`PHLivePhotoView` + PhotoKit `PHLivePhoto`。
//!
//! 点击实况后按资产标识向 PhotoKit 请求系统实况对象（iCloud 下载、静图与伴生视频配对、
//! 关键帧均由系统处理），把原生视图精确贴在静态图的真实显示矩形上原位播放；
//! 播完由 delegate 通知 GPUI 主线程收起视图，静态图无缝接管。
#![allow(unexpected_cfgs)] // objc msg_send 宏内部的 cfg(feature = "cargo-clippy") 不是本 crate 的 feature

use std::ptr;
use std::sync::{Arc, Mutex, OnceLock};

use block2::RcBlock;
use core_graphics::geometry::{CGPoint, CGRect, CGSize};
use gpui_kit::Window;
use objc::declare::ClassDecl;
use objc::runtime::{Class, Object, Protocol, Sel, NO, YES};
use objc::{class, msg_send, sel, sel_impl};
use objc2_foundation::NSDictionary;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::live_view::{AppleLiveLoadOutcome, AppleLiveViewEvent};
use super::macos::{RetainedObject, asset_from_id};
use super::{ImageCallbackDecision, classify_image_result};
#[link(name = "PhotosUI", kind = "framework")]
unsafe extern "C" {}

type LivePhotoResultBlock = RcBlock<dyn Fn(*mut std::ffi::c_void, *mut NSDictionary)>;

// PhotoKit / AppKit 枚举值（Objective-C 头文件常量）。
const PH_IMAGE_REQUEST_VERSION_CURRENT: isize = 0;
const PH_IMAGE_REQUEST_DELIVERY_HIGH_QUALITY: isize = 1;
const PH_IMAGE_CONTENT_MODE_ASPECT_FIT: isize = 0;
const PH_LIVE_PHOTO_PLAYBACK_STYLE_FULL: isize = 1;
const NS_SUBVIEW_POSITIONED_ABOVE: isize = 1;

/// 与 AppKit `NSPoint` 同布局，供 `hitTest:` 回调签名使用。
#[repr(C)]
struct NSPoint {
    x: f64,
    y: f64,
}

unsafe impl objc::Encode for NSPoint {
    fn encode() -> objc::Encoding {
        // SAFETY: "{CGPoint=dd}" 与 #[repr(C)] 的两个 f64 完全一致。
        unsafe { objc::Encoding::from_str("{CGPoint=dd}") }
    }
}

/// 保留 PhotoKit 返回的 `PHLivePhoto` 所有权，可跨线程交给主线程挂载。
struct RetainedPhoto(*mut Object);

// SAFETY: 只保存 `PHLivePhoto` 的 +1 引用；ObjC 对象 retain/release 线程安全。
unsafe impl Send for RetainedPhoto {}

impl Drop for RetainedPhoto {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _: () = msg_send![self.0, release];
            }
        }
    }
}

struct Pending {
    local_id: String,
    generation: u64,
    photo: RetainedPhoto,
}

struct ActivePlayback {
    local_id: String,
    generation: u64,
    /// 本次播放的令牌，用于过滤迟到/重复的 delegate 回调。
    token: u64,
    /// 是否已收到 `willBeginPlayback`：未真正起播的 didEnd 不算自然结束。
    begun: bool,
}

#[derive(Default)]
struct SharedState {
    /// 当前有效请求的（asset, generation）；过期回调据此丢弃。
    current: Option<(String, u64)>,
    /// 当前请求是否仍在 PhotoKit 队列中（决定停止时是否需要 cancelImageRequest）。
    request_in_flight: bool,
    /// 已就绪但尚未挂载播放的实况对象。
    pending: Option<Pending>,
    /// 正在播放的（asset, generation）；播完 delegate 回传该身份。
    active: Option<ActivePlayback>,
    next_play_token: u64,
}

struct Shared {
    tx: async_channel::Sender<AppleLiveViewEvent>,
    state: Mutex<SharedState>,
}

impl Shared {
    fn new(tx: async_channel::Sender<AppleLiveViewEvent>) -> Self {
        Self {
            tx,
            state: Mutex::new(SharedState::default()),
        }
    }

    fn begin_request(&self, local_id: &str, generation: u64) {
        let old_pending = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.current = Some((local_id.to_string(), generation));
            state.request_in_flight = true;
            state.active = None;
            state.pending.take()
        };
        drop(old_pending);
    }

    fn is_current(&self, local_id: &str, generation: u64) -> bool {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state
            .current
            .as_ref()
            .is_some_and(|(id, g)| id == local_id && *g == generation)
    }

    /// 保存就绪实况并发 `Ready` 事件；仅在仍是当前请求时生效。
    fn store_and_notify_ready(&self, local_id: &str, generation: u64, photo: *mut Object) -> bool {
        unsafe {
            let _: () = msg_send![photo, retain];
        }
        let (accepted, old_pending) = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state
                .current
                .as_ref()
                .is_some_and(|(id, g)| id == local_id && *g == generation)
            {
                state.request_in_flight = false;
                let old = state.pending.replace(Pending {
                    local_id: local_id.to_string(),
                    generation,
                    photo: RetainedPhoto(photo),
                });
                (true, old)
            } else {
                (false, None)
            }
        };
        drop(old_pending);
        if !accepted {
            unsafe {
                let _: () = msg_send![photo, release];
            }
            return false;
        }
        let _ = self.tx.try_send(AppleLiveViewEvent::Loaded {
            local_id: local_id.to_string(),
            generation,
            outcome: AppleLiveLoadOutcome::Ready,
        });
        true
    }

    fn send_outcome_if_current(
        &self,
        local_id: &str,
        generation: u64,
        outcome: AppleLiveLoadOutcome,
    ) {
        let accepted = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state
                .current
                .as_ref()
                .is_some_and(|(id, g)| id == local_id && *g == generation)
            {
                state.request_in_flight = false;
                true
            } else {
                false
            }
        };
        if !accepted {
            return;
        }
        let _ = self.tx.try_send(AppleLiveViewEvent::Loaded {
            local_id: local_id.to_string(),
            generation,
            outcome,
        });
    }

    /// 把就绪实况交给视图播放：同时登记播放令牌与 active，供播完 delegate 精准回传。
    fn take_pending_for_play(&self, local_id: &str, generation: u64) -> Option<(Pending, u64)> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state
            .current
            .as_ref()
            .is_some_and(|(id, g)| id == local_id && *g == generation)
        {
            return None;
        }
        let pending = state.pending.take()?;
        if pending.local_id != local_id || pending.generation != generation {
            state.pending = Some(pending);
            return None;
        }
        state.next_play_token = state.next_play_token.wrapping_add(1);
        if state.next_play_token == 0 {
            state.next_play_token = 1;
        }
        let token = state.next_play_token;
        state.active = Some(ActivePlayback {
            local_id: local_id.to_string(),
            generation,
            token,
            begun: false,
        });
        Some((pending, token))
    }

    fn mark_begun(&self, token: u64) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(active) = state.active.as_mut()
            && active.token == token
        {
            active.begun = true;
        }
    }

    fn is_active_token(&self, token: u64) -> bool {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state
            .active
            .as_ref()
            .is_some_and(|active| active.token == token)
    }

    fn has_active(&self) -> bool {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.active.is_some()
    }

    /// 仅当令牌匹配且确实起播过时才认领本次自然结束。
    fn take_finished_token(&self, token: u64) -> Option<(String, u64)> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let matched = state
            .active
            .as_ref()
            .is_some_and(|active| active.token == token && active.begun);
        if !matched {
            return None;
        }
        let active = state.active.take()?;
        Some((active.local_id, active.generation))
    }

    /// 主动暂停/停止时收走 active；返回之前是否真的在播放。
    fn take_active(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.active.take().is_some()
    }

    /// 全量清空；返回（请求是否仍在途, 播放是否仍在进行）。
    fn clear_all(&self) -> (bool, bool) {
        let (was_in_flight, was_active, pending) = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let was_in_flight = std::mem::replace(&mut state.request_in_flight, false);
            state.current = None;
            let pending = state.pending.take();
            let was_active = state.active.take().is_some();
            (was_in_flight, was_active, pending)
        };
        drop(pending);
        (was_in_flight, was_active)
    }

    /// 仅当仍是当前请求时清空；返回（是否匹配, 请求是否仍在途, 播放是否在进行, 待释放对象）。
    fn clear_if_current(
        &self,
        local_id: &str,
        generation: u64,
    ) -> (bool, bool, bool, Option<Pending>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let matches = state
            .current
            .as_ref()
            .is_some_and(|(id, g)| id == local_id && *g == generation);
        if !matches {
            return (false, false, false, None);
        }
        state.current = None;
        let was_in_flight = std::mem::replace(&mut state.request_in_flight, false);
        let was_active = state
            .active
            .as_ref()
            .is_some_and(|active| active.local_id == local_id && active.generation == generation);
        if was_active {
            state.active = None;
        }
        (true, was_in_flight, was_active, state.pending.take())
    }
}

struct Host {
    shared: Arc<Shared>,
    events: async_channel::Receiver<AppleLiveViewEvent>,
    view: Option<*mut Object>,
    parent: usize,
    gpui: usize,
    shared_raw: usize,
    request_id: i32,
    pending_block: Option<LivePhotoResultBlock>,
    asset_guard: Option<RetainedObject>,
    hidden: bool,
    frame_key: Option<(f64, f64, f64, f64, f64)>,
}

impl Host {
    fn new() -> Self {
        let (tx, rx) = async_channel::unbounded();
        Self {
            shared: Arc::new(Shared::new(tx)),
            events: rx,
            view: None,
            parent: 0,
            gpui: 0,
            shared_raw: 0,
            request_id: 0,
            pending_block: None,
            asset_guard: None,
            hidden: true,
            frame_key: None,
        }
    }

    fn request(&mut self, local_id: &str, generation: u64, max_dim_px: f64) -> bool {
        self.stop();
        self.shared.begin_request(local_id, generation);

        let shared = self.shared.clone();
        let block_local_id = local_id.to_string();
        let block: LivePhotoResultBlock = RcBlock::new(
            move |live_photo_ptr: *mut std::ffi::c_void, info: *mut NSDictionary| {
                let live_photo = live_photo_ptr.cast::<Object>();
                let outcome = objc::rc::autoreleasepool(|| {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let meta = unsafe { super::macos_image::parse_image_result_meta(info) };
                        match classify_image_result(!live_photo.is_null(), &meta) {
                            ImageCallbackDecision::EncodeImage => {
                                shared.store_and_notify_ready(
                                    &block_local_id,
                                    generation,
                                    live_photo,
                                );
                                None
                            }
                            ImageCallbackDecision::WaitDegraded => None,
                            ImageCallbackDecision::Canceled => Some(AppleLiveLoadOutcome::Canceled),
                            ImageCallbackDecision::CloudOnly => Some(AppleLiveLoadOutcome::CloudOnly),
                            ImageCallbackDecision::Failed(message) => {
                                Some(AppleLiveLoadOutcome::Failed(message))
                            }
                        }
                    }))
                    .unwrap_or_else(|_| {
                        crate::logging::line("WARN", "apple-live callback panicked");
                        Some(AppleLiveLoadOutcome::Failed(
                            crate::i18n::t("实况读取回调异常").to_string(),
                        ))
                    })
                });
                if let Some(outcome) = outcome {
                    shared.send_outcome_if_current(&block_local_id, generation, outcome);
                }
            },
        );

        let (asset_guard, request_id) = objc::rc::autoreleasepool(|| unsafe {
            let asset = asset_from_id(local_id);
            if asset.is_null() {
                return (None, 0i32);
            }
            let _: () = msg_send![asset, retain];
            let guard = RetainedObject(asset);
            let opts: *mut Object = msg_send![class!(PHLivePhotoRequestOptions), new];
            if opts.is_null() {
                return (Some(guard), 0i32);
            }
            let _: () = msg_send![opts, setVersion: PH_IMAGE_REQUEST_VERSION_CURRENT];
            let _: () = msg_send![opts, setDeliveryMode: PH_IMAGE_REQUEST_DELIVERY_HIGH_QUALITY];
            let _: () = msg_send![opts, setNetworkAccessAllowed: YES];
            let manager: *mut Object = msg_send![class!(PHImageManager), defaultManager];
            if manager.is_null() {
                let _: () = msg_send![opts, release];
                return (Some(guard), 0i32);
            }
            let edge = max_dim_px.clamp(64.0, 4096.0);
            let size = CGSize::new(edge, edge);
            let block_ptr = RcBlock::as_ptr(&block) as *mut Object;
            let id: i32 = msg_send![manager,
                requestLivePhotoForAsset: asset
                targetSize: size
                contentMode: PH_IMAGE_CONTENT_MODE_ASPECT_FIT
                options: opts
                resultHandler: block_ptr
            ];
            let _: () = msg_send![opts, release];
            (Some(guard), id)
        });

        if asset_guard.is_none() || request_id == 0 {
            crate::logging::line("WARN", "apple-live request failed (asset unavailable)");
            let outcome = AppleLiveLoadOutcome::Failed(crate::i18n::t("无法请求实况照片").to_string());
            self.shared.send_outcome_if_current(local_id, generation, outcome);
            return false;
        }
        self.asset_guard = asset_guard;
        self.pending_block = Some(block);
        self.request_id = request_id;
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn play(
        &mut self,
        local_id: &str,
        generation: u64,
        rect: (f32, f32, f32, f32),
        radius: f32,
        muted: bool,
        volume: f32,
        window: &Window,
    ) -> bool {
        let Some(view) = self.ensure_view(window) else {
            return false;
        };
        let Some((pending, token)) = self.shared.take_pending_for_play(local_id, generation) else {
            return false;
        };
        // 实况对象已就绪：完整结果回调已结束，释放请求守卫与 block。
        self.asset_guard = None;
        self.pending_block = None;
        self.request_id = 0;
        self.apply_frame(view, rect, radius, window);
        unsafe {
            let obj = &mut *(view as *mut Object);
            *obj.get_mut_ivar::<usize>("ff_token") = token as usize;
            let _: () = msg_send![view, setDelegate: view];
            let _: () = msg_send![view, setLivePhoto: pending.photo.0];
            let badge: *mut Object = msg_send![view, livePhotoBadgeView];
            if !badge.is_null() { let _: () = msg_send![badge, setHidden: YES]; }
            let _: () = msg_send![view, setContentMode: PH_IMAGE_CONTENT_MODE_ASPECT_FIT];
            let _: () = msg_send![view, setMuted: if muted { YES } else { NO }];
            let _: () = msg_send![view, setAudioVolume: volume.clamp(0.0, 1.0)];
            let _: () = msg_send![view, setHidden: NO];
        }
        self.hidden = false;
        drop(pending);
        // 等当前主循环回合结束、原生视图完成 livePhoto 装载后再开播，避免未就绪就起播导致跳帧/显快。
        let shared = self.shared.clone();
        let view_addr = view as usize;
        let start_block: RcBlock<dyn Fn()> = RcBlock::new(move || unsafe {
            if !shared.is_active_token(token) {
                return;
            }
            let view = view_addr as *mut Object;
            let _: () = msg_send![view, startPlaybackWithStyle: PH_LIVE_PHOTO_PLAYBACK_STYLE_FULL];
        });
        unsafe {
            let queue: *mut Object = msg_send![class!(NSOperationQueue), mainQueue];
            if !queue.is_null() {
                let ptr = RcBlock::as_ptr(&start_block) as *mut Object;
                let _: () = msg_send![queue, addOperationWithBlock: ptr];
            } else {
                let _: () =
                    msg_send![view, startPlaybackWithStyle: PH_LIVE_PHOTO_PLAYBACK_STYLE_FULL];
            }
        }
        true
    }

    fn sync(
        &mut self,
        visible: bool,
        rect: Option<(f32, f32, f32, f32)>,
        radius: f32,
        window: &Window,
    ) {
        let (true, Some(rect)) = (visible, rect) else {
            self.pause_playback();
            return;
        };
        if !self.shared.has_active() {
            self.pause_playback();
            return;
        }
        let Some(view) = self.ensure_view(window) else {
            return;
        };
        self.apply_frame(view, rect, radius, window);
        if self.hidden {
            unsafe { let _: () = msg_send![view, setHidden: NO]; }
            self.hidden = false;
        }
    }

    fn stop(&mut self) {
        let (was_in_flight, was_active) = self.shared.clear_all();
        self.cancel_photo_request(was_in_flight);
        if self.view.is_some() {
            let stop_playback = was_active || !self.hidden;
            self.hide_view(stop_playback);
        }
    }

    fn stop_if_current(&mut self, local_id: &str, generation: u64) -> bool {
        let (matched, was_in_flight, was_active, pending) =
            self.shared.clear_if_current(local_id, generation);
        if !matched {
            return false;
        }
        drop(pending);
        self.cancel_photo_request(was_in_flight);
        if self.view.is_some() {
            let stop_playback = was_active || !self.hidden;
            self.hide_view(stop_playback);
        }
        true
    }

    fn events(&self) -> async_channel::Receiver<AppleLiveViewEvent> {
        self.events.clone()
    }

    fn cancel_photo_request(&mut self, in_flight: bool) {
        self.asset_guard = None;
        self.pending_block = None;
        if self.request_id != 0 {
            let id = self.request_id;
            self.request_id = 0;
            if in_flight {
                unsafe {
                    let manager: *mut Object = msg_send![class!(PHImageManager), defaultManager];
                    if !manager.is_null() { let _: () = msg_send![manager, cancelImageRequest: id]; }
                }
            }
        }
    }

    fn pause_playback(&mut self) {
        let was_active = self.shared.take_active();
        if self.view.is_none() {
            return;
        }
        if was_active || !self.hidden {
            self.hide_view(true);
        }
    }

    fn hide_view(&mut self, stop_playback: bool) {
        let Some(view) = self.view else {
            self.hidden = true;
            return;
        };
        unsafe {
            // 先解绑 delegate 并清空令牌，再 stopPlayback：主动停止产生的 didEnd 不穿透到下一次播放。
            let _: () = msg_send![view, setDelegate: ptr::null_mut::<Object>()];
            let obj = &mut *(view as *mut Object);
            *obj.get_mut_ivar::<usize>("ff_token") = 0;
            if stop_playback {
                let _: () = msg_send![view, stopPlayback];
            }
            let _: () = msg_send![view, setLivePhoto: ptr::null_mut::<Object>()];
            let _: () = msg_send![view, setHidden: YES];
        }
        self.hidden = true;
    }

    fn ensure_view(&mut self, window: &Window) -> Option<*mut Object> {
        let (gpui, parent) = appkit_parent(window)?;
        if let Some(view) = self.view {
            if self.parent != parent as usize {
                unsafe {
                    let _: () = msg_send![view, removeFromSuperview];
                    let _: () = msg_send![parent, addSubview: view positioned: NS_SUBVIEW_POSITIONED_ABOVE relativeTo: gpui];
                }
                self.parent = parent as usize; self.gpui = gpui as usize;
                self.frame_key = None;
            }
            return Some(view);
        }
        let cls = live_photo_view_class()?;
        let frame = CGRect::new(&CGPoint::new(0.0, 0.0), &CGSize::new(1.0, 1.0));
        let view: *mut Object = unsafe {
            let allocated: *mut Object = msg_send![cls, alloc];
            let view: *mut Object = msg_send![allocated, initWithFrame: frame];
            if view.is_null() {
                return None;
            }
            let shared_raw = Arc::into_raw(self.shared.clone()) as usize;
            {
                let obj = &mut *(view as *mut Object);
                *obj.get_mut_ivar::<usize>("ff_shared") = shared_raw;
                *obj.get_mut_ivar::<usize>("ff_token") = 0;
            }
            self.shared_raw = shared_raw;
            let _: () = msg_send![view, setWantsLayer: YES]; let _: () = msg_send![view, setHidden: YES];
            let _: () = msg_send![parent, addSubview: view positioned: NS_SUBVIEW_POSITIONED_ABOVE relativeTo: gpui];
            view
        };
        self.view = Some(view);
        self.parent = parent as usize; self.gpui = gpui as usize;
        self.hidden = true;
        self.frame_key = None;
        Some(view)
    }

    fn apply_frame(
        &mut self,
        view: *mut Object,
        rect: (f32, f32, f32, f32),
        radius: f32,
        window: &Window,
    ) {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return;
        };
        let gpui = handle.ns_view.as_ptr() as *mut Object;
        let base: CGRect = unsafe { msg_send![gpui, frame] };
        let (x, y) = (rect.0 as f64, rect.1 as f64);
        let (w, h) = (rect.2.max(1.0) as f64, rect.3.max(1.0) as f64);
        let (origin_x, origin_y) = (base.origin.x + x, base.origin.y + base.size.height - y - h);
        let radius = radius.max(0.0) as f64;
        let key = (origin_x, origin_y, w, h, radius);
        if self.frame_key == Some(key) {
            return;
        }
        let frame = CGRect::new(&CGPoint::new(origin_x, origin_y), &CGSize::new(w, h));
        unsafe {
            let _: () = msg_send![view, setFrame: frame];
            let layer: *mut Object = msg_send![view, layer];
            if !layer.is_null() {
                let _: () = msg_send![layer, setCornerRadius: radius];
                let _: () = msg_send![layer, setMasksToBounds: YES];
            }
        }
        self.frame_key = Some(key);
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
        if let Some(view) = self.view.take() {
            unsafe {
                crate::platform::give_up_focus_from_view(view, self.gpui as *mut Object);
                let _: () = msg_send![view, setDelegate: ptr::null_mut::<Object>()]; let _: () = msg_send![view, removeFromSuperview];
                if self.shared_raw != 0 {
                    let _ = Arc::from_raw(self.shared_raw as *const Shared);
                    self.shared_raw = 0;
                }
                let _: () = msg_send![view, release];
            }
        }
    }
}

fn appkit_parent(window: &Window) -> Option<(*mut Object, *mut Object)> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    unsafe {
        let gpui = handle.ns_view.as_ptr() as *mut Object;
        let parent: *mut Object = msg_send![gpui, superview];
        if gpui.is_null() || parent.is_null() {
            None
        } else {
            Some((gpui, parent))
        }
    }
}

fn live_photo_view_class() -> Option<&'static Class> {
    static CLASS: OnceLock<Option<&'static Class>> = OnceLock::new();
    *CLASS.get_or_init(|| {
        let superclass = Class::get("PHLivePhotoView")?;
        if let Some(existing) = Class::get("FullfoldLivePhotoView") {
            return Some(existing);
        }
        let mut decl = ClassDecl::new("FullfoldLivePhotoView", superclass)?;
        decl.add_ivar::<usize>("ff_shared");
        decl.add_ivar::<usize>("ff_token");
        if let Some(protocol) = Protocol::get("PHLivePhotoViewDelegate") {
            decl.add_protocol(protocol);
        }
        unsafe {
            decl.add_method(sel!(hitTest:), hit_test as extern "C" fn(&Object, Sel, NSPoint) -> *mut Object);
            decl.add_method(sel!(acceptsFirstResponder), accepts_first_responder as extern "C" fn(&Object, Sel) -> objc::runtime::BOOL);
            decl.add_method(sel!(livePhotoView:didEndPlaybackWithStyle:), did_end_playback as extern "C" fn(&Object, Sel, *mut Object, isize));
            decl.add_method(sel!(livePhotoView:willBeginPlaybackWithStyle:), will_begin_playback as extern "C" fn(&Object, Sel, *mut Object, isize));
        }
        Some(decl.register())
    })
}

/// 鼠标事件原样穿透给 GPUI（缩放/拖拽/切图/按钮点击继续生效）。
extern "C" fn hit_test(_: &Object, _: Sel, _: NSPoint) -> *mut Object {
    ptr::null_mut()
}

extern "C" fn accepts_first_responder(_: &Object, _: Sel) -> objc::runtime::BOOL { NO }
extern "C" fn did_end_playback(this: &Object, _: Sel, _view: *mut Object, _style: isize) {
    unsafe {
        let raw = *this.get_ivar::<usize>("ff_shared");
        if raw == 0 {
            return;
        }
        let token = *this.get_ivar::<usize>("ff_token");
        if token == 0 {
            return;
        }
        let shared = &*(raw as *const Shared);
        if let Some((local_id, generation)) = shared.take_finished_token(token as u64) {
            let obj = &mut *(this as *const Object as *mut Object);
            *obj.get_mut_ivar::<usize>("ff_token") = 0;
            let _ = shared.tx.try_send(AppleLiveViewEvent::Ended {
                local_id,
                generation,
            });
        }
    }
}

extern "C" fn will_begin_playback(this: &Object, _: Sel, _view: *mut Object, _style: isize) {
    unsafe {
        let raw = *this.get_ivar::<usize>("ff_shared");
        if raw == 0 {
            return;
        }
        let token = *this.get_ivar::<usize>("ff_token");
        if token == 0 {
            return;
        }
        let shared = &*(raw as *const Shared);
        shared.mark_begun(token as u64);
    }
}

/// 供 AppView 持有的原生实况视图宿主。
pub(crate) struct AppleLivePhotoView {
    host: Host,
}

impl AppleLivePhotoView {
    pub(crate) fn new() -> Self {
        Self { host: Host::new() }
    }
    pub(crate) fn events(&self) -> async_channel::Receiver<AppleLiveViewEvent> {
        self.host.events()
    }
    pub(crate) fn request(&mut self, local_id: &str, generation: u64, max_dim_px: f64) -> bool {
        self.host.request(local_id, generation, max_dim_px)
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
        self.host
            .play(local_id, generation, rect, radius, muted, volume, window)
    }

    pub(crate) fn sync(
        &mut self,
        visible: bool,
        rect: Option<(f32, f32, f32, f32)>,
        radius: f32,
        window: &Window,
    ) {
        self.host.sync(visible, rect, radius, window);
    }

    pub(crate) fn stop(&mut self) {
        self.host.stop();
    }
    pub(crate) fn stop_if_current(&mut self, local_id: &str, generation: u64) -> bool {
        self.host.stop_if_current(local_id, generation)
    }
}
