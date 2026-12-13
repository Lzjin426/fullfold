//! Shared full-window backdrop for modal and preview surfaces.

use gpui_kit::*;

/// Build the color layer; event handling remains with the owning surface.
pub(crate) fn backdrop(color: Hsla) -> Div {
    div().absolute().inset_0().bg(color)
}
