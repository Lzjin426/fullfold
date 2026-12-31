//! Windows 原生内嵌 WebView 后端：WebView2 CompositionController 挂到
//! gpui-fast 的 DirectComposition native surface（共享同一棵合成树）。
//!
//! 不再创建子 HWND、不再使用 GDI 窗口区域挖洞：WebView2 的 root visual 直接
//! 指向 gpui-fast native surface 的 `IDCompositionVisual`，几何全部落在 native
//! surface bounds（物理像素）上；前景 UI 由 GPUI overlay 表面绘制。合成提交按需
//! 触发（bounds/可见性/页面几何变化与页面加载完成），不再 60Hz 轮询空提交。

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, RwLock};

use gpui_kit::{
    Bounds, DevicePixels, DispatchEventResult, MouseButton, PlatformInput, Point, ScrollDelta,
    Size, WindowCompositionSurface,
};
use raw_window_handle::RawWindowHandle;
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2CompositionControllerCompletedHandler,
    AcceleratorKeyPressedEventHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    ExecuteScriptCompletedHandler, NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, WebMessageReceivedEventHandler, WebResourceRequestedEventHandler,
};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows061::core::{HSTRING, Interface as _, PCWSTR, PWSTR};
use windows061::Win32::Foundation::{HWND, POINT, RECT};
use windows061::Win32::UI::Shell::SHCreateMemStream;
use windows061::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows061::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_KEYDOWN};

use super::protocol::{
    external_link, navigation_allowed, new_window_action, respond, theme_backdrop_js, trace,
    NewWindowAction, SnapshotMount,
};
use super::windows_input::{Geom, WinShared};
use super::windows_support::{
    EMBED_URL_PREFIX, add_init_script, build_filtered_request, build_web_resource_response,
    clone_visual_to_061, execute_script, push_page_geometry_to, set_native_bounds, user_data_dir,
    webview_target_url,
};
use super::{CreateJob, NativeWebView, PageGeometry, VideoPlayerOptions};

type IUnknown062 = windows::core::IUnknown;
type IUnknown061 = windows061::core::IUnknown;


/// 一个真实存在的 WebView2 CompositionController 实例。
pub(crate) struct Live {
    shared: Rc<RefCell<WinShared>>,
    native: WindowCompositionSurface,
    /// 保活 gpui-fast portal 的 `IDCompositionVisual`（0.62 IUnknown）。
    _visual062: IUnknown062,
}

impl NativeWebView for Live {
    fn set_rect(
        &self,
        origin: (f64, f64),
        size: (f64, f64),
        scale: f32,
    ) -> Result<(), String> {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        {
            let mut state = self.shared.borrow_mut();
            state.geom.x = origin.0 as f32;
            state.geom.y = origin.1 as f32;
            state.geom.w = size.0.max(0.0) as f32;
            state.geom.h = size.1.max(0.0) as f32;
            state.geom.scale = scale;
        }
        let x_dev = (origin.0 * scale as f64).round() as i32;
        let y_dev = (origin.1 * scale as f64).round() as i32;
        let w_dev = (size.0.max(0.0) * scale as f64).round().max(0.0) as i32;
        let h_dev = (size.1.max(0.0) * scale as f64).round().max(0.0) as i32;
        let surface = self
            .native
            .platform_surface()
            .map_err(|err| format!("native surface unavailable: {err:#}"))?;
        surface
            .set_bounds(Bounds {
                origin: Point {
                    x: DevicePixels(x_dev),
                    y: DevicePixels(y_dev),
                },
                size: Size {
                    width: DevicePixels(w_dev.max(1)),
                    height: DevicePixels(h_dev.max(1)),
                },
            })
            .map_err(|err| format!("native surface set_bounds: {err:#}"))?;

        let (controller, controller3, webview) = {
            let state = self.shared.borrow();
            (
                state.controller.clone(),
                state.controller3.clone(),
                state.webview.clone(),
            )
        };
        if let Some(controller) = controller {
            let rect = RECT {
                left: 0,
                top: 0,
                right: w_dev.max(1),
                bottom: h_dev.max(1),
            };
            unsafe {
                controller
                    .SetBounds(rect)
                    .map_err(|err| format!("SetBounds: {err}"))?;
            }
        }
        if let Some(c3) = controller3 {
            unsafe {
                let _ = c3.SetRasterizationScale(scale as f64);
            }
        }
        if let Some(webview) = webview {
            let page = self.shared.borrow().page_geom;
            push_page_geometry_to(&webview, page);
        }
        Ok(())
    }

    fn set_page_geometry(&self, geometry: Option<PageGeometry>) -> Result<(), String> {
        self.shared.borrow_mut().page_geom = geometry;
        let webview = self.shared.borrow().webview.clone();
        match webview {
            Some(webview) => {
                push_page_geometry_to(&webview, geometry);
                Ok(())
            }
            None => Err("WebView2 尚未就绪".to_string()),
        }
    }

    fn set_visible(&self, visible: bool) -> Result<(), String> {
        self.shared.borrow_mut().geom.visible = visible;
        if !visible {
            self.shared.borrow_mut().local_capture = false;
        }
        let controller = self.shared.borrow().controller.clone();
        if let Some(controller) = controller {
            unsafe {
                controller
                    .SetIsVisible(visible)
                    .map_err(|err| format!("SetIsVisible: {err}"))?;
            }
        }
        let surface = self
            .native
            .platform_surface()
            .map_err(|err| format!("native surface unavailable: {err:#}"))?;
        surface
            .set_visible(visible)
            .map_err(|err| format!("native surface set_visible: {err:#}"))?;
        Ok(())
    }

    fn focus_parent(&self) -> Result<(), String> {
        let hwnd = self.shared.borrow().parent_hwnd;
        if hwnd != 0 {
            unsafe {
                let _ = SetFocus(Some(HWND(hwnd as *mut c_void)));
            }
        }
        Ok(())
    }

    fn focus_webview(&self) -> Result<(), String> {
        let controller = self.shared.borrow().controller.clone();
        if let Some(controller) = controller {
            unsafe {
                controller
                    .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
                    .map_err(|err| format!("MoveFocus: {err}"))?;
            }
        }
        Ok(())
    }

    fn load(&self, url: &str) -> Result<(), String> {
        let webview = self
            .shared
            .borrow()
            .webview
            .clone()
            .ok_or_else(|| "WebView2 尚未就绪".to_string())?;
        let target = webview_target_url(url);
        unsafe {
            webview
                .Navigate(&HSTRING::from(target.as_str()))
                .map_err(|err| format!("Navigate: {err}"))?;
        }
        Ok(())
    }

    fn eval(&self, js: &str) -> Result<(), String> {
        let webview = self
            .shared
            .borrow()
            .webview
            .clone()
            .ok_or_else(|| "WebView2 尚未就绪".to_string())?;
        execute_script(&webview, js);
        Ok(())
    }

    fn commit(&self) {
        if let Err(err) = self.native.commit() {
            trace(format!("composition commit failed: {err:#}"));
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let (controller, webview) = {
            let mut state = self.shared.borrow_mut();
            state.alive = false;
            state.local_capture = false;
            state.geom.visible = false;
            let webview = state.webview.take();
            let composition = state.composition_controller.take();
            let controller = state.controller.take();
            state.controller3 = None;
            let _ = composition;
            (controller, webview)
        };
        drop(webview);
        if let Some(controller) = controller {
            unsafe {
                let _ = controller.Close();
            }
        }
        if let Ok(surface) = self.native.platform_surface() {
            let _ = surface.set_visible(false);
            let _ = surface.commit();
        }
        trace("windows webview destroyed");
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create(
    raw: RawWindowHandle,
    native_surface: Option<WindowCompositionSurface>,
    native_input: Option<crate::platform::composition::NativeInputRouter>,
    mount: SnapshotMount,
    video_options: Arc<RwLock<VideoPlayerOptions>>,
    url: &str,
    origin: (f64, f64),
    size: (f64, f64),
    scale: f32,
    bg: (u8, u8, u8),
    links: async_channel::Sender<String>,
    ipc: async_channel::Sender<String>,
) -> Result<Live, String> {
    let hwnd_raw = match raw {
        RawWindowHandle::Win32(handle) => handle.hwnd.get() as isize,
        other => return Err(format!("不支持的窗口句柄：{other:?}")),
    };
    let Some(native) = native_surface else {
        return Err("窗口未启用 gpui-fast composition，无法挂载 WebView2 原生表面".to_string());
    };
    let visual062 = native
        .platform_surface()
        .map_err(|err| format!("native surface unavailable: {err:#}"))?
        .platform_handle()
        .map_err(|err| format!("native surface handle: {err:#}"))?
        .downcast::<IUnknown062>()
        .map_err(|_| "gpui-fast native surface handle 不是 DirectComposition visual".to_string())?;
    let visual062 = *visual062;
    let visual061 = clone_visual_to_061(&visual062);
    let Some(data_dir) = user_data_dir() else {
        return Err(
            "无法创建 WebView2 数据目录（用户数据目录不可写），已退回浏览器打开".to_string(),
        );
    };

    unsafe {
        let _ = windows061::Win32::System::Com::CoInitializeEx(
            None,
            windows061::Win32::System::Com::COINIT_APARTMENTTHREADED,
        );
    }

    let options = CoreWebView2EnvironmentOptions::default();
    unsafe {
        options.set_additional_browser_arguments(
            "--autoplay-policy=no-user-gesture-required \
--disable-background-timer-throttling --disable-renderer-backgrounding \
--disable-features=msWebOOUI,msPdfOOUI"
                .to_string(),
        );
    }
    let options_com = ICoreWebView2EnvironmentOptions::from(options);
    let data_hstring = HSTRING::from(data_dir.to_string_lossy().as_ref());
    let (env_tx, env_rx) = std::sync::mpsc::channel();
    let env_handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |result, environment| {
            result?;
            let environment = environment.ok_or_else(|| {
                windows061::core::Error::from(windows061::Win32::Foundation::E_POINTER)
            })?;
            env_tx
                .send(environment)
                .map_err(|_| windows061::core::Error::from(windows061::Win32::Foundation::E_UNEXPECTED))?;
            Ok(())
        },
    ));
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &data_hstring,
            &options_com,
            &env_handler,
        )
        .map_err(|err| format!("创建 WebView2 环境失败：{err}"))?;
    }
    let environment = webview2_com::wait_with_pump(env_rx)
        .map_err(|err| format!("等待 WebView2 环境失败：{err}"))?;
    let env3 = environment
        .cast::<ICoreWebView2Environment3>()
        .map_err(|err| format!("WebView2 环境不支持 CompositionController：{err}"))?;

    let (ctl_tx, ctl_rx) = std::sync::mpsc::channel();
    let ctl_handler = CreateCoreWebView2CompositionControllerCompletedHandler::create(Box::new(
        move |result, controller| {
            result?;
            let controller = controller.ok_or_else(|| {
                windows061::core::Error::from(windows061::Win32::Foundation::E_POINTER)
            })?;
            ctl_tx
                .send(controller)
                .map_err(|_| windows061::core::Error::from(windows061::Win32::Foundation::E_UNEXPECTED))?;
            Ok(())
        },
    ));
    unsafe {
        env3.CreateCoreWebView2CompositionController(HWND(hwnd_raw as *mut c_void), &ctl_handler)
            .map_err(|err| format!("创建 WebView2 CompositionController 失败：{err}"))?;
    }
    let composition_controller = webview2_com::wait_with_pump(ctl_rx)
        .map_err(|err| format!("等待 WebView2 CompositionController 失败：{err}"))?;
    let controller = composition_controller
        .cast::<ICoreWebView2Controller>()
        .map_err(|err| format!("WebView2 controller 转换失败：{err}"))?;
    unsafe {
        composition_controller
            .SetRootVisualTarget(&visual061)
            .map_err(|err| format!("绑定 WebView2 RootVisualTarget 失败：{err}"))?;
        controller
            .SetIsVisible(true)
            .map_err(|err| format!("WebView2 SetIsVisible 失败：{err}"))?;
    }
    if let Ok(controller2) = controller.cast::<ICoreWebView2Controller2>() {
        unsafe {
            let _ = controller2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                R: bg.0,
                G: bg.1,
                B: bg.2,
                A: 255,
            });
        }
    }
    let controller3 = controller.cast::<ICoreWebView2Controller3>().ok();
    if let Some(c3) = &controller3 {
        unsafe {
            let _ = c3.SetShouldDetectMonitorScaleChanges(false);
            let _ = c3.SetRasterizationScale(if scale > 0.0 && scale.is_finite() {
                scale as f64
            } else {
                1.0
            });
        }
    }
    let webview = unsafe {
        controller
            .CoreWebView2()
            .map_err(|err| format!("获取 WebView2 实例失败：{err}"))?
    };

    let shared = Rc::new(RefCell::new(WinShared {
        controller: Some(controller.clone()),
        composition_controller: Some(composition_controller.clone()),
        webview: Some(webview.clone()),
        controller3: controller3.clone(),
        geom: Geom {
            x: origin.0 as f32,
            y: origin.1 as f32,
            w: size.0.max(0.0) as f32,
            h: size.1.max(0.0) as f32,
            scale: if scale > 0.0 && scale.is_finite() {
                scale
            } else {
                1.0
            },
            visible: true,
        },
        page_geom: None,
        parent_hwnd: hwnd_raw,
        local_capture: false,
        alive: true,
    }));

    let mut accel_token = 0i64;
    // 关闭 WebView2 自带浏览器快捷键（Ctrl+F/打印/刷新），由 GPUI 统一接管全局快捷键。
    if let Ok(settings) = unsafe { webview.Settings() }
        && let Ok(settings3) = settings.cast::<ICoreWebView2Settings3>()
    {
        unsafe {
            let _ = settings3.SetAreBrowserAcceleratorKeysEnabled(false);
        }
    }
    // WebView 持焦点时把命中 GPUI 全局快捷键的按键交还主窗口（其余按键/IME 留在 WebView）。
    let accel_shared = shared.clone();
    let accel_handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else {
            return Ok(());
        };
        let mut kind = COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN;
        if unsafe { args.KeyEventKind(&mut kind) }.is_err()
            || !matches!(
                kind,
                COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                    | COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
            )
        {
            return Ok(());
        }
        let mut vk = 0u32;
        let mut lparam = 0i32;
        if unsafe { args.VirtualKey(&mut vk) }.is_err()
            || unsafe { args.KeyEventLParam(&mut lparam) }.is_err()
        {
            return Ok(());
        }
        if !super::windows_input::should_forward_global_shortcut(vk) {
            return Ok(());
        }
        let hwnd = accel_shared.borrow().parent_hwnd;
        if hwnd != 0 {
            let root = HWND(hwnd as *mut c_void);
            unsafe {
                let _ = SetFocus(Some(root));
                let _ = args.SetHandled(true);
                let _ = PostMessageW(
                    Some(root),
                    WM_KEYDOWN,
                    windows061::Win32::Foundation::WPARAM(vk as usize),
                    windows061::Win32::Foundation::LPARAM(lparam as isize),
                );
            }
        }
        Ok(())
    }));
    let _ = unsafe { controller.add_AcceleratorKeyPressed(&accel_handler, &mut accel_token) };
    // 设备丢失 / 合成器重建后，gpui-fast 会换掉 native visual 并回调这里；
    // 把 WebView2 的 RootVisualTarget 重绑到新 visual（失败只记日志不崩溃）。
    let recovery_shared = shared.clone();
    let recovery_native = native.clone();
    let recovery = native
        .platform_surface()
        .and_then(|surface| {
            surface.set_compositor_recreated_callback(std::rc::Rc::new(move |_context| {
                let controller = recovery_shared.borrow().composition_controller.clone();
                let Some(controller) = controller else {
                    return Ok(());
                };
                let handle = recovery_native.platform_surface()?.platform_handle()?;
                let visual062 = handle
                    .downcast::<IUnknown062>()
                    .map_err(|_| {
                        std::io::Error::new(
                            std::io::ErrorKind::Other,
                            "native surface handle is not IUnknown",
                        )
                    })?;
                let visual061 = clone_visual_to_061(&visual062);
                unsafe {
                    controller.SetRootVisualTarget(&visual061)?;
                }
                let _ = recovery_native.commit();
                trace("webview2 root visual rebound after compositor recreate");
                Ok(())
            }))
        });
    if let Err(err) = recovery {
        trace(format!("register compositor recovery callback failed: {err:#}"));
    }
    // 注册输入转发（gpui-fast 合成树事件 → WebView2 鼠标输入）。
    if let Some(router) = native_input {
        let input_shared = shared.clone();
        *router.borrow_mut() = Some(Box::new(move |event: &PlatformInput| {
            input_shared.borrow_mut().handle_input(event)
        }));
    }

    // 1) IPC 桥（window.ipc.postMessage 由脚本垫片转成 chrome.webview.postMessage）。
    add_init_script(
        &webview,
        "Object.defineProperty(window, 'ipc', { value: Object.freeze({ postMessage: s => window.chrome.webview.postMessage(s) }), configurable: false });",
    )
    .map_err(|err| format!("注入 WebView2 ipc 垫片失败：{err}"))?;
    for script in [
        theme_backdrop_js(bg),
        super::protocol::image_preview_js(),
        super::annotations_js::annotations_js(),
        super::adopt_js::adopt_image_js(),
        super::find_js::find_js(),
    ] {
        let _ = add_init_script(&webview, &script);
    }

    // 2) 自定义协议：Windows 以 http://fullfold.* 形式走 WebResourceRequested。
    let filter = HSTRING::from(format!("{EMBED_URL_PREFIX}*"));
    unsafe {
        webview
            .AddWebResourceRequestedFilter(&filter, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)
            .map_err(|err| format!("注册 fullfold 协议过滤器失败：{err}"))?;
    }
    let response_env = environment.clone();
    let response_mount = mount.clone();
    let response_video = video_options.clone();
    let resource_handler = WebResourceRequestedEventHandler::create(Box::new(
        move |_sender, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let request = match unsafe { args.Request() } {
                Ok(request) => request,
                Err(err) => {
                    trace(format!("web resource request missing: {err}"));
                    return Ok(());
                }
            };
            let mut uri_raw = PWSTR::null();
            if unsafe { request.Uri(&mut uri_raw) }.is_err() {
                return Ok(());
            }
            let uri = webview2_com::take_pwstr(uri_raw);
            let built = build_filtered_request(&request, &uri);
            let response = match built {
                Ok(request) => respond(&response_mount, &response_video, request),
                Err(err) => {
                    trace(format!("web resource request build failed: {err}"));
                    wry::http::Response::builder()
                        .status(400)
                        .body(std::borrow::Cow::Borrowed(&b"bad request"[..]))
                        .unwrap_or_else(|_| {
                            wry::http::Response::new(std::borrow::Cow::Borrowed(&b"error"[..]))
                        })
                }
            };
            match build_web_resource_response(&response_env, response) {
                Ok(response) => {
                    let _ = unsafe { args.SetResponse(&response) };
                }
                Err(err) => trace(format!("web resource response failed: {err}")),
            }
            Ok(())
        },
    ));
    let mut token = 0i64;
    unsafe {
        webview
            .add_WebResourceRequested(&resource_handler, &mut token)
            .map_err(|err| format!("注册 fullfold 协议回调失败：{err}"))?;
    }

    // 3) WebMessageReceived → 宿主 IPC 通道。
    let ipc_handler = WebMessageReceivedEventHandler::create(Box::new(move |_sender, args| {
        if let Some(args) = args {
            let mut raw = PWSTR::null();
            if unsafe { args.TryGetWebMessageAsString(&mut raw) }.is_ok() {
                let text = webview2_com::take_pwstr(raw);
                let _ = ipc.try_send(text);
            }
        }
        Ok(())
    }));
    unsafe {
        webview
            .add_WebMessageReceived(&ipc_handler, &mut token)
            .map_err(|err| format!("注册 WebView2 消息回调失败：{err}"))?;
    }

    // 4) 导航拦截：站外链接交给系统浏览器（不劫持主页导航）。
    let nav_links = links.clone();
    let nav_handler = NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else {
            return Ok(());
        };
        let mut raw = PWSTR::null();
        if unsafe { args.Uri(&mut raw) }.is_err() {
            return Ok(());
        }
        let uri = webview2_com::take_pwstr(raw);
        if navigation_allowed(&uri) {
            return Ok(());
        }
        if let Some(link) = external_link(&uri) {
            let _ = nav_links.try_send(link);
        }
        unsafe {
            let _ = args.SetCancel(true);
        }
        Ok(())
    }));
    unsafe {
        webview
            .add_NavigationStarting(&nav_handler, &mut token)
            .map_err(|err| format!("注册 WebView2 导航回调失败：{err}"))?;
    }

    // 5) 新窗口请求（target=_blank / window.open）。
    let new_links = links.clone();
    let nav_webview = webview.clone();
    let new_window_handler = NewWindowRequestedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else {
            return Ok(());
        };
        let mut raw = PWSTR::null();
        if unsafe { args.Uri(&mut raw) }.is_err() {
            return Ok(());
        }
        let uri = webview2_com::take_pwstr(raw);
        match new_window_action(&uri) {
            NewWindowAction::OpenExternal(link) => {
                let _ = new_links.try_send(link);
            }
            NewWindowAction::Allow => {
                let target = webview_target_url(&uri);
                let _ = unsafe { nav_webview.Navigate(&HSTRING::from(target.as_str())) };
            }
            NewWindowAction::Deny => {}
        }
        unsafe {
            let _ = args.SetHandled(true);
        }
        Ok(())
    }));
    unsafe {
        webview
            .add_NewWindowRequested(&new_window_handler, &mut token)
            .map_err(|err| format!("注册 WebView2 新窗口回调失败：{err}"))?;
    }

    // 6) 导航完成：重新下发页面几何（滚动裁剪/缩放）并确保焦点路径正确。
    let page_shared = shared.clone();
    let completed_handler = NavigationCompletedEventHandler::create(Box::new(move |_sender, _args| {
        let (webview, page) = {
            let state = page_shared.borrow();
            (state.webview.clone(), state.page_geom)
        };
        if let Some(webview) = webview {
            push_page_geometry_to(&webview, page);
        }
        Ok(())
    }));
    unsafe {
        webview
            .add_NavigationCompleted(&completed_handler, &mut token)
            .map_err(|err| format!("注册 WebView2 导航完成回调失败：{err}"))?;
    }

    set_native_bounds(&native, origin, size, scale, true)?;
    let initial_w = (size.0.max(0.0) * scale.max(0.0) as f64).round().max(1.0) as i32;
    let initial_h = (size.1.max(0.0) * scale.max(0.0) as f64).round().max(1.0) as i32;
    unsafe {
        let _ = controller.SetBounds(RECT {
            left: 0,
            top: 0,
            right: initial_w,
            bottom: initial_h,
        });
    }
    let target = webview_target_url(url);
    unsafe {
        webview
            .Navigate(&HSTRING::from(target.as_str()))
            .map_err(|err| format!("WebView2 Navigate 失败：{err}"))?;
    }
    trace(format!(
        "created composition webview url={url} rect={origin:?}/{size:?} scale={scale} data_dir={}",
        data_dir.display()
    ));
    Ok(Live {
        shared,
        native,
        _visual062: visual062,
    })
}
