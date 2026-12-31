//! GPUI 真分层合成：base → 原生 WebView 表面 → overlay。
//!
//! 窗口启用 gpui-fast window composition 后，主界面根视图画在 base 表面，
//! 原生 WebView（WebView2 / WKWebView）挂在 native surface，所有会覆盖它的
//! 前景 UI 通过 [`CompositionOverlay`] 画到 overlay 表面。这样不再需要旧
//! `SetWindowRgn`/CALayer mask 矩形挖洞，视频与卡片/toast 的半透明叠加、
//! 圆角、阴影和点击命中的层序都由合成器完成。

use std::rc::Rc;

use gpui_kit::{ParentElement as _, Styled as _};

use gpui_kit::{
    AnyElement, App, Bounds, CompositionSurfaceId, DevicePixels, DispatchEventResult, Element,
    ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, PlatformInput,
    Window, WindowCompositionSurface,
};

/// 原生窗口层输入消费者：在启动时随合成树注册，WebView 创建后把当前实例接入。
pub(crate) type NativeInputRouter =
    std::rc::Rc<std::cell::RefCell<Option<Box<dyn FnMut(&PlatformInput) -> DispatchEventResult>>>>;

/// 一个窗口当前启用的合成层句柄。
#[derive(Clone)]
pub(crate) struct WindowCompositionHost {
    /// 画所有前景浮层的 GPUI overlay 表面。
    pub overlay: CompositionSurfaceId,
    /// 挂原生 WebView 的 native 表面（随窗口存活并复用）。
    pub native: WindowCompositionSurface,
    /// native 表面的稳定 ID。
    pub native_id: CompositionSurfaceId,
    /// 原生 WebView 接入的输入转发槽。
    pub native_input: NativeInputRouter,
}

impl WindowCompositionHost {
    pub(crate) fn native_bounds(&self) -> Option<Bounds<DevicePixels>> {
        self.native
            .platform_surface()
            .ok()
            .map(|surface| surface.bounds())
    }
}

/// 在当前窗口启用合成并创建复用的 native 表面。
/// 失败（例如平台不支持或 DComp 不可用）返回 `None`，调用方走安全降级。
pub(crate) fn init_window_composition(window: &Window) -> Option<WindowCompositionHost> {
    let result = (|| -> Result<WindowCompositionHost, String> {
        let comp = window
            .enable_window_composition()
            .map_err(|err| format!("enable_window_composition: {err:#}"))?;
        let overlay = comp.overlay_surface();
        let native = comp
            .create_native_surface()
            .map_err(|err| format!("create_native_surface: {err:#}"))?;
        let native_id = native.id();
        let native_input: NativeInputRouter = std::rc::Rc::new(std::cell::RefCell::new(None));
        let input_slot = native_input.clone();
        comp.on_input(native_id, move |event| {
            let mut slot = input_slot.borrow_mut();
            match slot.as_mut() {
                Some(handler) => handler(event),
                None => DispatchEventResult {
                    propagate: true,
                    default_prevented: false,
                },
            }
        })
        .map_err(|err| format!("on_input: {err:#}"))?;
        Ok(WindowCompositionHost {
            overlay,
            native,
            native_id,
            native_input,
        })
    })();
    match result {
        Ok(host) => {
            crate::logging::line("INFO", "window composition enabled (base/native/overlay)");
            Some(host)
        }
        Err(err) => {
            crate::logging::line("warn", &format!("window composition unavailable: {err}"));
            None
        }
    }
}

/// 把 `child`（含其 hitbox）画到 overlay 表面。
pub(crate) fn overlay_element(surface: CompositionSurfaceId, child: AnyElement) -> AnyElement {
    CompositionOverlay { surface, child }.into_any_element()
}

pub(crate) struct CompositionOverlay {
    surface: CompositionSurfaceId,
    child: AnyElement,
}

impl Element for CompositionOverlay {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let surface = self.surface;
        let child = &mut self.child;
        if let Err(err) =
            window.with_composition_surface(surface, |window| child.prepaint(window, cx))
        {
            crate::logging::line("warn", &format!("overlay prepaint failed: {err:#}"));
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let surface = self.surface;
        let child = &mut self.child;
        if let Err(err) =
            window.with_composition_surface(surface, |window| child.paint(window, cx))
        {
            crate::logging::line("warn", &format!("overlay paint failed: {err:#}"));
        }
    }
}

impl crate::AppView {
    /// 当前窗口若已启用合成，返回 overlay 表面 ID。
    pub(crate) fn composition_overlay_surface(&self) -> Option<CompositionSurfaceId> {
        self.composition.as_ref().map(|host| host.overlay)
    }

    pub(crate) fn composition_enabled(&self) -> bool {
        self.composition.is_some()
    }

    /// 把前景元素路由到当前窗口的 overlay 表面；未启用合成时原样返回（安全降级）。
    pub(crate) fn compose_overlay(&self, child: AnyElement) -> AnyElement {
        match self.composition_overlay_surface() {
            Some(surface) => overlay_element(surface, child),
            None => child,
        }
    }

    /// 包装一个可选前景元素到 overlay 表面；None 保持 None。
    pub(crate) fn compose_overlay_opt<T: IntoElement>(
        &self,
        child: Option<T>,
    ) -> Option<AnyElement> {
        child.map(|child| self.compose_overlay(child.into_any_element()))
    }

    /// 批量包装：把一组前景元素合并成一个 overlay 图层。
    pub(crate) fn compose_overlay_children(
        &self,
        children: Vec<AnyElement>,
    ) -> Option<AnyElement> {
        if children.is_empty() {
            return None;
        }
        let container = gpui_kit::div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .children(children)
            .into_any_element();
        Some(self.compose_overlay(container))
    }
}

/// `Rc` 引用仅用于让未使用导入告警在无 Windows/macOS 构建下保持干净。
#[allow(dead_code)]
fn _keep_rc(_: Rc<()>) {}
