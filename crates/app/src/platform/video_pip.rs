//! 场景 7 & 8 · 独立置顶可拖动等比缩放悬浮小窗（PiP）跨平台实现。
//!
//! - Windows：`WindowKind::PopUp`（原生 `WS_EX_TOOLWINDOW | WS_EX_TOPMOST` 无边框置顶）+ `SetWindowPos` 拖动/等比缩放；
//! - macOS：`WindowKind::Floating`（原生 `NSFloatingWindowLevel` 无边框置顶）+ `NSWindow` 拖动/等比缩放；
//! - Linux / Wasm：安全降级空桩，保证跨端与 `wasm32` 门禁 0 报错。

use std::path::PathBuf;

use crate::platform::webview::{VideoPage, VideoPlayerOptions};

/// 启动独立视频悬浮小窗所需的完整规格。
#[derive(Clone, Debug)]
pub(crate) struct PipLaunchSpec {
    pub item_id: String,
    pub video_id: String,
    pub title: String,
    pub files_root: PathBuf,
    pub video_page: VideoPage,
    pub video_options: VideoPlayerOptions,
    pub width: u32,
    pub height: u32,
    pub poster_path: Option<PathBuf>,
}

/// 活跃悬浮小窗的句柄（由主窗口 `VideoState` 持有，用于互斥切换与收回原位）。
#[derive(Clone)]
pub(crate) struct PipHandle {
    pub item_id: String,
    pub video_id: String,
    #[cfg(not(target_family = "wasm"))]
    pub window: gpui_kit::AnyWindowHandle,
}

#[cfg(not(target_family = "wasm"))]
mod desktop {
    use gpui_kit::assets::IconName;
    use gpui_kit::component::{h_flex, v_flex};
    use gpui_kit::*;

    use super::{PipHandle, PipLaunchSpec};
    use crate::AppView;
    use crate::platform::webview::{
        SnapshotFrame, SnapshotHost, VideoIpcEvent, parse_video_ipc_message,
    };
    use crate::ui::video::geometry::pip_video_box;
    use crate::ui::widgets::icon_el;

    /// 独立置顶悬浮小窗的 GPUI 根视图：100% 等比承载无黑边 WebView 播放器。
    pub(crate) struct PipWindowView {
        spec: PipLaunchSpec,
        host: SnapshotHost,
        app: WeakEntity<AppView>,
        main_window: AnyWindowHandle,
        cur_w: f32,
        cur_h: f32,
        topmost_applied: bool,
        closing: bool,
    }

    impl PipWindowView {
        fn new(
            spec: PipLaunchSpec,
            app: WeakEntity<AppView>,
            main_window: AnyWindowHandle,
            init_w: f32,
            init_h: f32,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> Self {
            let mut host = SnapshotHost::new();
            host.set_backdrop_color((14, 16, 20));
            host.set_video_options(spec.video_options.clone());

            let ipc_rx = host.image_previews();
            let app_ipc = app.clone();
            let main_win = main_window;
            let item_id = spec.item_id.clone();
            let vid_id = spec.video_id.clone();

            cx.spawn_in(window, async move |this, cx| {
                while let Ok(message) = ipc_rx.recv().await {
                    let Some(event) = parse_video_ipc_message(&message) else {
                        continue;
                    };
                    match event {
                        VideoIpcEvent::Progress { video_id, sec } => {
                            let _ = app_ipc.update(cx, |app, _| {
                                app.video.record_progress_for(&item_id, &video_id, sec);
                            });
                        }
                        VideoIpcEvent::Meta { width, height, .. } => {
                            let _ = app_ipc.update(cx, |app, _| {
                                app.video
                                    .probed_dims
                                    .insert((item_id.clone(), vid_id.clone()), (width, height));
                            });
                            let _ = this.update_in(cx, |view, window, cx| {
                                if view.spec.width != width || view.spec.height != height {
                                    view.spec.width = width;
                                    view.spec.height = height;
                                    let (nw, nh) = pip_video_box(width, height, view.cur_w);
                                    view.cur_w = nw;
                                    view.cur_h = nh;
                                    resize_pip_window(window, nw, nh);
                                    cx.notify();
                                }
                            });
                        }
                        VideoIpcEvent::Prefs {
                            volume,
                            muted,
                            rate_x100,
                        } => {
                            let _ = app_ipc.update(cx, |app, _| {
                                app.apply_video_playback_prefs(volume, muted, rate_x100);
                            });
                        }
                        VideoIpcEvent::PipMove { dx, dy } => {
                            let _ = this.update_in(cx, |_view, window, _cx| {
                                move_pip_window(window, dx, dy);
                            });
                        }
                        VideoIpcEvent::PipResize { dw } => {
                            let _ = this.update_in(cx, |view, window, cx| {
                                let (nw, nh) =
                                    pip_video_box(view.spec.width, view.spec.height, view.cur_w + dw as f32);
                                if (nw - view.cur_w).abs() >= 1.0 || (nh - view.cur_h).abs() >= 1.0 {
                                    view.cur_w = nw;
                                    view.cur_h = nh;
                                    resize_pip_window(window, nw, nh);
                                    cx.notify();
                                }
                            });
                        }
                        VideoIpcEvent::PipReturn {
                            video_id,
                            sec,
                            playing,
                        } => {
                            let _ = this.update_in(cx, |view, window, _cx| {
                                view.closing = true;
                                view.host.destroy();
                                window.remove_window();
                            });
                            let item_ret = item_id.clone();
                            let _ = main_win.update(cx, |_, window, cx| {
                                let _ = app_ipc.update(cx, |app, cx| {
                                    app.video.pip = None;
                                    app.video.record_progress_for(&item_ret, &video_id, sec);
                                    app.jump_to_video_article(
                                        item_ret.clone(),
                                        video_id.clone(),
                                        playing,
                                        window,
                                        cx,
                                    );
                                    window.activate_window();
                                });
                            });
                            break;
                        }
                        VideoIpcEvent::PipClose { video_id, sec } => {
                            let _ = app_ipc.update(cx, |app, cx| {
                                app.video.record_progress_for(&item_id, &video_id, sec);
                                app.video.pip = None;
                                app.notify_reader_text_view(cx);
                                cx.notify();
                            });
                            let _ = this.update_in(cx, |view, window, _cx| {
                                view.closing = true;
                                view.host.destroy();
                                window.remove_window();
                            });
                            break;
                        }
                        _ => {}
                    }
                }
            })
            .detach();

            let weak_self = cx.weak_entity();
            let app_close = app.clone();
            window.on_window_should_close(cx, move |_window, cx| {
                let _ = weak_self.update(cx, |view, _| {
                    view.closing = true;
                    view.host.destroy();
                });
                let _ = app_close.update(cx, |app, cx| {
                    app.video.pip = None;
                    app.notify_reader_text_view(cx);
                    cx.notify();
                });
                true
            });

            Self {
                spec,
                host,
                app,
                main_window,
                cur_w: init_w,
                cur_h: init_h,
                topmost_applied: false,
                closing: false,
            }
        }

        fn sync_webview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
            if self.closing || !crate::snapshot_webview::video_webview_supported() {
                return;
            }
            let vp = window.viewport_size();
            let scale = window.scale_factor();
            let frame = SnapshotFrame {
                mode_snapshot: false,
                video: Some(self.spec.video_page.clone()),
                occluded: false,
                destroy: false,
                item_id: self.spec.item_id.clone(),
                files_root: self.spec.files_root.clone(),
                origin: (0.0, 0.0),
                size: (vp.width.as_f32() as f64, vp.height.as_f32() as f64),
                scale: if scale > 0.0 { scale } else { 1.0 },
                release_focus: false,
            };
            let actions = self.host.sync(&frame);
            if let Some(job) = actions.create {
                let generation = job.generation;
                cx.spawn_in(window, async move |this, cx| {
                    let prepared = this.update_in(cx, |view, window, _| {
                        if !view.host.create_is_current(generation, &job.item_id) {
                            return None;
                        }
                        crate::snapshot_webview::current_raw(window)
                    });
                    let Ok(Some(raw)) = prepared else {
                        return;
                    };
                    let built = crate::snapshot_webview::create(raw, &job);
                    let _ = this.update(cx, |view, cx| {
                        match built {
                            Ok(live) => view.host.install(generation, live, &job.item_id),
                            Err(err) => view.host.fail(generation, err),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }

    impl Render for PipWindowView {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            if !self.topmost_applied {
                self.topmost_applied = true;
                apply_always_on_top(window);
            }
            let vp = window.viewport_size();
            if vp.width.as_f32() > 10.0 && vp.height.as_f32() > 10.0 {
                self.cur_w = vp.width.as_f32();
                self.cur_h = vp.height.as_f32();
            }
            self.sync_webview(window, cx);

            let mut root = div()
                .id("pip:root")
                .relative()
                .size_full()
                .bg(rgb(0x0E1014))
                .overflow_hidden();

            if let Some(poster) = self.spec.poster_path.clone() {
                root = root.child(
                    img(poster)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                );
            }

            // WebView 初始化期间或非 WebView 平台兜底：提供安静的「回原文 / 关闭」悬浮条。
            if !crate::snapshot_webview::video_webview_supported() {
                let app_ret = self.app.clone();
                let main_win = self.main_window;
                let item_id = self.spec.item_id.clone();
                let vid_id = self.spec.video_id.clone();
                let app_close = self.app.clone();
                root = root.child(
                    v_flex()
                        .absolute()
                        .inset_0()
                        .p(px(10.))
                        .justify_between()
                        .bg(hsla(0., 0., 0., 0.36))
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .max_w(px(200.))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_size(px(11.5))
                                        .text_color(hsla(0., 0., 1., 0.9))
                                        .child(self.spec.title.clone()),
                                )
                                .child(
                                    div()
                                        .id("pip:fallback-close")
                                        .w(px(22.))
                                        .h(px(22.))
                                        .rounded(px(6.))
                                        .bg(hsla(0., 0., 0., 0.5))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .child(icon_el(IconName::X, 12., hsla(0., 0., 1., 0.9)))
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            view.closing = true;
                                            let _ = app_close.update(cx, |app, cx| {
                                                app.video.pip = None;
                                                cx.notify();
                                            });
                                            window.remove_window();
                                        })),
                                ),
                        )
                        .child(
                            h_flex().justify_end().child(
                                div()
                                    .id("pip:fallback-back")
                                    .h(px(24.))
                                    .px(px(9.))
                                    .rounded(px(6.))
                                    .bg(hsla(0., 0., 0., 0.55))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(px(11.5))
                                    .text_color(hsla(0., 0., 1., 0.92))
                                    .child(crate::i18n::t("回原文 ↗"))
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.closing = true;
                                        window.remove_window();
                                        let iid = item_id.clone();
                                        let vid = vid_id.clone();
                                        let _ = main_win.update(cx, |_, win, cx| {
                                            let _ = app_ret.update(cx, |app, cx| {
                                                app.video.pip = None;
                                                app.jump_to_video_article(iid, vid, true, win, cx);
                                                win.activate_window();
                                            });
                                        });
                                    })),
                            ),
                        ),
                );
            }
            root
        }
    }

    /// 打开独立置顶悬浮小窗（初始位于当前屏幕右下角，按视频真实比例贴合）。
    pub(crate) fn open_pip_window(
        spec: PipLaunchSpec,
        app: WeakEntity<AppView>,
        main_window: AnyWindowHandle,
        cx: &mut App,
    ) -> std::result::Result<PipHandle, String> {
        let default_w = if spec.height > spec.width && spec.width > 0 {
            240.0
        } else {
            360.0
        };
        let (pip_w, pip_h) = pip_video_box(spec.width, spec.height, default_w);
        let bounds = cx
            .displays()
            .first()
            .map(|display| {
                let b = display.visible_bounds();
                let x = (b.origin.x.as_f32() + b.size.width.as_f32() - pip_w - 28.0)
                    .max(b.origin.x.as_f32() + 16.0);
                let y = (b.origin.y.as_f32() + b.size.height.as_f32() - pip_h - 28.0)
                    .max(b.origin.y.as_f32() + 16.0);
                WindowBounds::Windowed(Bounds {
                    origin: point(px(x), px(y)),
                    size: size(px(pip_w), px(pip_h)),
                })
            })
            .unwrap_or_else(|| WindowBounds::centered(None, size(px(pip_w), px(pip_h)), cx));

        #[cfg(target_os = "windows")]
        let kind = WindowKind::PopUp;
        #[cfg(not(target_os = "windows"))]
        let kind = WindowKind::Floating;

        let options = WindowOptions {
            window_bounds: Some(bounds),
            titlebar: None,
            focus: true,
            show: true,
            kind,
            is_movable: true,
            is_resizable: true,
            is_minimizable: false,
            window_min_size: Some(size(px(180.), px(110.))),
            window_background: WindowBackgroundAppearance::Opaque,
            ..Default::default()
        };

        let item_id = spec.item_id.clone();
        let video_id = spec.video_id.clone();
        let handle = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| PipWindowView::new(spec, app, main_window, pip_w, pip_h, window, cx))
        })
        .map_err(|e| format!("打开悬浮小窗失败：{e}"))?;

        Ok(PipHandle {
            item_id,
            video_id,
            window: handle.0,
        })
    }

    #[cfg(target_os = "windows")]
    fn hwnd_from_window(window: &Window) -> Option<windows::Win32::Foundation::HWND> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let raw = HasWindowHandle::window_handle(window).ok()?.as_raw();
        match raw {
            RawWindowHandle::Win32(h) => {
                Some(windows::Win32::Foundation::HWND(h.hwnd.get() as *mut core::ffi::c_void))
            }
            _ => None,
        }
    }

    #[cfg(target_os = "windows")]
    fn apply_always_on_top(window: &Window) {
        use windows::Win32::UI::WindowsAndMessaging::{
            HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
        };
        if let Some(hwnd) = hwnd_from_window(window) {
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn move_pip_window(window: &Window, dx: f64, dy: f64) {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowRect, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE, SetWindowPos,
        };
        if let Some(hwnd) = hwnd_from_window(window) {
            let scale = window.scale_factor().max(1.0) as f64;
            let mut rect = RECT::default();
            unsafe {
                if GetWindowRect(hwnd, &mut rect).is_ok() {
                    let nx = rect.left + (dx * scale).round() as i32;
                    let ny = rect.top + (dy * scale).round() as i32;
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_TOPMOST),
                        nx,
                        ny,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn resize_pip_window(window: &mut Window, w: f32, h: f32) {
        use windows::Win32::UI::WindowsAndMessaging::{
            HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SetWindowPos,
        };
        if let Some(hwnd) = hwnd_from_window(window) {
            let scale = window.scale_factor().max(1.0);
            let pw = (w * scale).round().max(120.0) as i32;
            let ph = (h * scale).round().max(90.0) as i32;
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    pw,
                    ph,
                    SWP_NOMOVE | SWP_NOACTIVATE,
                );
            }
        }
        window.resize(size(px(w), px(h)));
    }

    #[cfg(target_os = "macos")]
    fn apply_always_on_top(_window: &Window) {
        // `WindowKind::Floating` 在 gpui-pre-macos 已设置 `NSFloatingWindowLevel`。
    }

    #[cfg(target_os = "macos")]
    fn move_pip_window(window: &Window, dx: f64, dy: f64) {
        use objc::{msg_send, sel, sel_impl};
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        if let RawWindowHandle::AppKit(appkit) = handle.as_raw() {
            let ns_view = appkit.ns_view.as_ptr() as *mut objc::runtime::Object;
            unsafe {
                let ns_win: *mut objc::runtime::Object = msg_send![ns_view, window];
                if ns_win.is_null() {
                    return;
                }
                let frame: objc2_core_foundation::CGRect = msg_send![ns_win, frame];
                let next_origin = objc2_core_foundation::CGPoint::new(
                    frame.origin.x + dx,
                    frame.origin.y - dy,
                );
                let _: () = msg_send![ns_win, setFrameOrigin: next_origin];
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn resize_pip_window(window: &mut Window, w: f32, h: f32) {
        window.resize(size(px(w), px(h)));
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    fn apply_always_on_top(_window: &Window) {}

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    fn move_pip_window(_window: &Window, _dx: f64, _dy: f64) {}

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    fn resize_pip_window(window: &mut Window, w: f32, h: f32) {
        window.resize(size(px(w), px(h)));
    }
}

#[cfg(not(target_family = "wasm"))]
pub(crate) use desktop::open_pip_window;
