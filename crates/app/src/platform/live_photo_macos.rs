//! macOS 本地实况伴生视频原生播放层：`AVPlayer` + `AVPlayerLayer`。
//!
//! 原生 `NSView` 子视图覆盖在静态图真实显示矩形上，鼠标事件穿透给 GPUI；
//! 视频层与静态图共用同一矩形与圆角，不显示系统控制条，`ResizeAspectFill` 不留黑框。

#![allow(unexpected_cfgs)]

use std::path::Path;
use std::ptr;
use std::sync::{Arc, Mutex, OnceLock};

use block2::RcBlock;
use core_graphics::geometry::{CGPoint, CGRect, CGSize};
use gpui_kit::Window;
use objc::declare::ClassDecl;
use objc::runtime::{Class, Object, Sel, NO, YES};
use objc::{class, msg_send, sel, sel_impl};
use objc2_foundation::NSString;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::{FrameApplyState, LiveFrameKey, LocalLiveViewEvent};

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}
#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {}

const NS_SUBVIEW_POSITIONED_ABOVE: isize = 1;

#[repr(C)]
struct NSPoint {
    x: f64,
    y: f64,
}

unsafe impl objc::Encode for NSPoint {
    fn encode() -> objc::Encoding {
        unsafe { objc::Encoding::from_str("{CGPoint=dd}") }
    }
}

#[derive(Default)]
struct PlaybackState {
    active: Option<(String, u64)>,
}

struct Shared {
    tx: async_channel::Sender<LocalLiveViewEvent>,
    state: Mutex<PlaybackState>,
}

impl Shared {
    fn new(tx: async_channel::Sender<LocalLiveViewEvent>) -> Self {
        Self {
            tx,
            state: Mutex::new(PlaybackState::default()),
        }
    }

    fn begin(&self, key: &str, generation: u64) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.active = Some((key.to_string(), generation));
    }

    fn is_active(&self) -> bool {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.active.is_some()
    }

    fn is_current(&self, key: &str, generation: u64) -> bool {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state
            .active
            .as_ref()
            .is_some_and(|(k, g)| k == key && *g == generation)
    }

    fn finish(&self, key: &str, generation: u64) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state
            .active
            .as_ref()
            .is_some_and(|(k, g)| k == key && *g == generation)
        {
            return false;
        }
        state.active = None;
        let _ = self.tx.try_send(LocalLiveViewEvent::Ended {
            key: key.to_string(),
            generation,
        });
        true
    }

    fn clear(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.active.take().is_some()
    }

    fn clear_if_current(&self, key: &str, generation: u64) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state
            .active
            .as_ref()
            .is_some_and(|(k, g)| k == key && *g == generation)
        {
            return false;
        }
        state.active = None;
        true
    }
}

struct Host {
    shared: Arc<Shared>,
    events: async_channel::Receiver<LocalLiveViewEvent>,
    view: Option<*mut Object>,
    player: *mut Object,
    player_item: *mut Object,
    player_layer: *mut Object,
    observer: *mut Object,
    observed_item: *mut Object,
    observer_block: Option<RcBlock<dyn Fn(*mut std::ffi::c_void)>>,
    parent: usize,
    /// 所属 GPUI 视图：移除前若焦点在实况视频视图内则归还给它。
    gpui: usize,
    hidden: bool,
    frame_state: FrameApplyState,
    layer_generation: u64,
}

// SAFETY: Host 只在 GPUI 主线程创建与使用；ObjC 指针只在该线程访问。
unsafe impl Send for Host {}

impl Host {
    fn new() -> Self {
        let (tx, rx) = async_channel::unbounded();
        Self {
            shared: Arc::new(Shared::new(tx)),
            events: rx,
            view: None,
            player: ptr::null_mut(),
            player_item: ptr::null_mut(),
            player_layer: ptr::null_mut(),
            observer: ptr::null_mut(),
            observed_item: ptr::null_mut(),
            observer_block: None,
            parent: 0,
            gpui: 0,
            hidden: true,
            frame_state: FrameApplyState::default(),
            layer_generation: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn play(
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
        if !path.is_file() {
            return Err(crate::i18n::t("实况伴生视频缺失").to_string());
        }
        let Some(view) = self.ensure_view(window) else {
            return Err(crate::i18n::t("无法播放实况照片").to_string());
        };
        self.teardown_player();
        self.shared.begin(key, generation);

        let ok = objc::rc::autoreleasepool(|| unsafe {
            let path_str = NSString::from_str(&path.to_string_lossy());
            let url = objc2_foundation::NSURL::fileURLWithPath(&path_str);
            let url_ptr = &*url as *const objc2_foundation::NSURL as *mut Object;
            let asset: *mut Object =
                msg_send![class!(AVURLAsset), URLAssetWithURL: url_ptr options: ptr::null_mut::<Object>()];
            if asset.is_null() {
                return false;
            }
            let item: *mut Object = msg_send![class!(AVPlayerItem), playerItemWithAsset: asset];
            if item.is_null() {
                return false;
            }
            let player: *mut Object = msg_send![class!(AVPlayer), playerWithPlayerItem: item];
            if player.is_null() {
                return false;
            }
            let layer: *mut Object = msg_send![class!(AVPlayerLayer), playerLayerWithPlayer: player];
            if layer.is_null() {
                return false;
            }
            let _: () = msg_send![player, setMuted: if muted { YES } else { objc::runtime::NO }];
            let _: () = msg_send![player, setVolume: volume.clamp(0.0, 1.0)];
            let _: () = msg_send![player, setActionAtItemEnd: 1isize]; // AVPlayerActionAtItemEndPause
            let gravity = NSString::from_str("AVLayerVideoGravityResizeAspectFill");
            let gravity_ptr = &*gravity as *const NSString as *mut Object;
            let _: () = msg_send![layer, setVideoGravity: gravity_ptr];
            let clear: *mut Object = msg_send![class!(NSColor), clearColor];
            if !clear.is_null() {
                let cg: *mut std::ffi::c_void = msg_send![clear, CGColor];
                if !cg.is_null() {
                    let _: () = msg_send![layer, setBackgroundColor: cg];
                }
            }
            let view_layer: *mut Object = msg_send![view, layer];
            if view_layer.is_null() {
                return false;
            }
            let _: () = msg_send![view_layer, addSublayer: layer];
            // 观察自然播完：回调只认当前 key/generation，旧播完事件不会误停新播放。
            let shared = self.shared.clone();
            let block_key = key.to_string();
            let block: RcBlock<dyn Fn(*mut std::ffi::c_void)> =
                RcBlock::new(move |_notification: *mut std::ffi::c_void| {
                    shared.finish(&block_key, generation);
                });
            let center: *mut Object = msg_send![class!(NSNotificationCenter), defaultCenter];
            let name = NSString::from_str("AVPlayerItemDidPlayToEndTimeNotification");
            let name_ptr = &*name as *const NSString as *mut Object;
            let block_ptr = RcBlock::as_ptr(&block) as *mut Object;
            let observer: *mut Object = msg_send![
                center,
                addObserverForName: name_ptr
                object: item
                queue: ptr::null_mut::<Object>()
                usingBlock: block_ptr
            ];
            // 对象所有权：player/item/layer 由 autorelease 池持有，这里 retain 留给 Host。
            let _: () = msg_send![player, retain];
            let _: () = msg_send![item, retain];
            let _: () = msg_send![layer, retain];
            if !observer.is_null() {
                let _: () = msg_send![observer, retain];
            }
            self.player = player;
            self.player_item = item;
            self.player_layer = layer;
            self.layer_generation = self.layer_generation.wrapping_add(1).max(1);
            self.observer = observer;
            self.observed_item = item;
            self.observer_block = Some(block);
            true
        });
        if !ok {
            self.shared.clear_if_current(key, generation);
            self.teardown_player();
            return Err(crate::i18n::t("无法播放实况照片").to_string());
        }
        self.apply_frame(view, rect, radius, window);
        unsafe {
            let _: () = msg_send![view, setHidden: objc::runtime::NO];
            let _: () = msg_send![self.player, play];
        }
        self.hidden = false;
        Ok(())
    }

    fn sync(
        &mut self,
        visible: bool,
        rect: Option<(f32, f32, f32, f32)>,
        radius: f32,
        window: &Window,
    ) {
        let (true, Some(rect)) = (visible, rect) else {
            self.stop_playback_only();
            return;
        };
        if !self.shared.is_active() {
            self.stop_playback_only();
            return;
        }
        let Some(view) = self.ensure_view(window) else {
            return;
        };
        self.apply_frame(view, rect, radius, window);
        if self.hidden {
            unsafe {
                let _: () = msg_send![view, setHidden: objc::runtime::NO];
            }
            self.hidden = false;
        }
    }

    fn is_active(&self) -> bool {
        self.shared.is_active()
    }

    fn stop(&mut self) {
        self.shared.clear();
        self.teardown_player();
        if self.view.is_some() {
            self.hide_view();
        }
    }

    fn stop_if_current(&mut self, key: &str, generation: u64) -> bool {
        if !self.shared.clear_if_current(key, generation) {
            return false;
        }
        self.teardown_player();
        if self.view.is_some() {
            self.hide_view();
        }
        true
    }

    fn stop_playback_only(&mut self) {
        if self.shared.clear() || self.player != ptr::null_mut() {
            self.teardown_player();
        }
        if self.view.is_some() {
            self.hide_view();
        }
    }

    fn teardown_player(&mut self) {
        unsafe {
            if !self.observer.is_null() {
                let center: *mut Object = msg_send![class!(NSNotificationCenter), defaultCenter];
                let _: () = msg_send![center, removeObserver: self.observer];
                let _: () = msg_send![self.observer, release];
                self.observer = ptr::null_mut();
            }
            if !self.player.is_null() {
                let _: () = msg_send![self.player, pause];
            }
            if !self.player_layer.is_null() {
                let _: () = msg_send![self.player_layer, setPlayer: ptr::null_mut::<Object>()];
                let _: () = msg_send![self.player_layer, removeFromSuperlayer];
                let _: () = msg_send![self.player_layer, release];
                self.player_layer = ptr::null_mut();
            }
            if !self.player.is_null() {
                let _: () = msg_send![self.player, replaceCurrentItemWithPlayerItem: ptr::null_mut::<Object>()];
                let _: () = msg_send![self.player, release];
                self.player = ptr::null_mut();
            }
            if !self.player_item.is_null() {
                let _: () = msg_send![self.player_item, release];
                self.player_item = ptr::null_mut();
            }
        }
        self.observed_item = ptr::null_mut();
        self.observer_block = None;
    }

    fn hide_view(&mut self) {
        if let Some(view) = self.view {
            unsafe {
                let _: () = msg_send![view, setHidden: YES];
            }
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
                self.parent = parent as usize;
                self.gpui = gpui as usize;
                self.frame_state.reset();
            }
            return Some(view);
        }
        let cls = video_view_class()?;
        let frame = CGRect::new(&CGPoint::new(0.0, 0.0), &CGSize::new(1.0, 1.0));
        let view: *mut Object = unsafe {
            let allocated: *mut Object = msg_send![cls, alloc];
            let view: *mut Object = msg_send![allocated, initWithFrame: frame];
            if view.is_null() {
                return None;
            }
            let _: () = msg_send![view, setWantsLayer: YES];
            let _: () = msg_send![view, setHidden: YES];
            let _: () = msg_send![parent, addSubview: view positioned: NS_SUBVIEW_POSITIONED_ABOVE relativeTo: gpui];
            view
        };
        self.view = Some(view);
        self.parent = parent as usize;
        self.gpui = gpui as usize;
        self.hidden = true;
        self.frame_state.reset();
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
        let x = rect.0 as f64;
        let y = rect.1 as f64;
        let w = rect.2.max(1.0) as f64;
        let h = rect.3.max(1.0) as f64;
        let origin_x = base.origin.x + x;
        let origin_y = base.origin.y + base.size.height - y - h;
        let radius = radius.max(0.0) as f64;
        let key = LiveFrameKey::new(origin_x, origin_y, w, h, radius);
        let plan = self.frame_state.plan(
            key,
            self.layer_generation,
            !self.player_layer.is_null(),
        );
        let frame = CGRect::new(&CGPoint::new(origin_x, origin_y), &CGSize::new(w, h));
        unsafe {
            if plan.apply_view {
                let _: () = msg_send![view, setFrame: frame];
                let layer: *mut Object = msg_send![view, layer];
                if !layer.is_null() {
                    let _: () = msg_send![layer, setCornerRadius: radius];
                    let _: () = msg_send![layer, setMasksToBounds: YES];
                }
            }
            if plan.apply_layer && !self.player_layer.is_null() {
                let bounds = CGRect::new(&CGPoint::new(0.0, 0.0), &CGSize::new(w, h));
                let _: () = msg_send![self.player_layer, setFrame: bounds];
            }
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.shared.clear();
        self.teardown_player();
        if let Some(view) = self.view.take() {
            unsafe {
                crate::platform::give_up_focus_from_view(view, self.gpui as *mut Object);
                let _: () = msg_send![view, removeFromSuperview];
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

fn video_view_class() -> Option<&'static Class> {
    static CLASS: OnceLock<Option<&'static Class>> = OnceLock::new();
    *CLASS.get_or_init(|| {
        let superclass = Class::get("NSView")?;
        if let Some(existing) = Class::get("FullfoldLiveVideoView") {
            return Some(existing);
        }
        let mut decl = ClassDecl::new("FullfoldLiveVideoView", superclass)?;
        unsafe {
            decl.add_method(
                sel!(hitTest:),
                hit_test as extern "C" fn(&Object, Sel, NSPoint) -> *mut Object,
            );
            decl.add_method(
                sel!(acceptsFirstResponder),
                accepts_first_responder as extern "C" fn(&Object, Sel) -> objc::runtime::BOOL,
            );
        }
        Some(decl.register())
    })
}

/// 鼠标事件原样穿透给 GPUI（缩放/拖拽/切图/关闭按钮继续生效）。
extern "C" fn hit_test(_: &Object, _: Sel, _: NSPoint) -> *mut Object {
    ptr::null_mut()
}

/// 纯展示实况视频视图绝不接收键盘焦点，避免抢占 GPUI 文本输入。
extern "C" fn accepts_first_responder(_: &Object, _: Sel) -> objc::runtime::BOOL {
    NO
}

/// 供 AppView / 对照窗持有的本地实况视频宿主。
pub(crate) struct LocalLiveVideoView {
    host: Host,
}

impl LocalLiveVideoView {
    pub(crate) fn new() -> Self {
        Self { host: Host::new() }
    }

    pub(crate) fn events(&self) -> async_channel::Receiver<LocalLiveViewEvent> {
        self.host.events.clone()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn play(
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
        self.host
            .play(key, generation, path, rect, radius, muted, volume, window)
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

    pub(crate) fn is_active(&self) -> bool {
        self.host.is_active()
    }

    pub(crate) fn stop(&mut self) {
        self.host.stop();
    }

    pub(crate) fn stop_if_current(&mut self, key: &str, generation: u64) -> bool {
        self.host.stop_if_current(key, generation)
    }
}
