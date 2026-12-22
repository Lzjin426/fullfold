//! 虚拟列表真实 prepaint 可见区间探针：包装首行元素，仅在真实 prepaint 回调登记首屏，
//! gpui-base `VirtualList::measure_item` 合成的 request_layout 测量调用不会进入 prepaint。

use std::ops::Range;

use gpui_kit::*;

use crate::AppView;

pub(crate) struct VisibleRangeProbe {
    view: Entity<AppView>,
    range: Range<usize>,
    child: AnyElement,
}

impl VisibleRangeProbe {
    pub(crate) fn new(view: Entity<AppView>, range: Range<usize>, child: AnyElement) -> Self {
        Self { view, range, child }
    }
}

impl Element for VisibleRangeProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let range = self.range.clone();
        let view = self.view.clone();
        let _ = view.update(cx, |app, cx| {
            app.record_prepaint_visible_range(range, cx);
        });
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}
