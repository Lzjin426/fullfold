use gpui_kit::*;

/// A vertical scroll area whose handle can also be used by keyboard navigation.
pub(crate) fn keyboard_scroll_column(
    id: &'static str,
    scroll: &gpui_kit::ScrollHandle,
    content: impl gpui_kit::IntoElement,
) -> gpui_kit::Div {
    use gpui_kit::base::{InteractiveElementExt, ScrollBounce};
    use gpui_kit::component::scroll::Scrollbar;
    let id = ElementId::from(id);
    let area = div()
        .id((id.clone(), "area"))
        .flex()
        .flex_col()
        .size_full()
        .overflow_y_scroll()
        .lock_scroll_axis()
        .track_scroll(scroll)
        .child(content);
    div()
        .relative()
        .flex_1()
        .min_h(px(0.))
        .overflow_hidden()
        .child(ScrollBounce::new((id, "bounce"), scroll, area))
        .child(Scrollbar::vertical(scroll).viewport_from_layout())
}
