//! 跨平台底层隔离层：集中封装平台能力快照、子进程调用、系统壳层与原生内嵌 WebView，
//! 避免 `Command::new` 与平台分支散落到业务和界面模块。

pub(crate) mod agent_setup;
pub(crate) mod apple_photos;
pub(crate) mod app_menu;
pub(crate) mod caps;
pub(crate) mod compare_window;
mod compare_window_motion;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod composition;
#[cfg(any(test, feature = "gpui-driver"))]
pub(crate) mod driver_scale;
pub(crate) mod locale;
pub(crate) mod live_photo;
#[cfg(target_os = "macos")]
pub(crate) mod macos_cg;
mod macos_focus;
pub(crate) mod media_probe;
pub(crate) mod pdf;
pub(crate) mod process;
pub(crate) mod quit_guard;
pub(crate) mod shell;
pub(crate) mod signal_cleanup;
#[doc(hidden)]
pub mod webview;

pub(crate) use caps::{caps, PlatformCaps};
pub(crate) use macos_focus::{focus_monitor_guard, install_focus_monitor};
#[cfg(target_os = "macos")]
pub(crate) use macos_focus::give_up_focus_from_view;

pub(crate) mod shortcut_window;
pub(crate) mod system_info;
pub(crate) mod window_geometry;

#[cfg(target_family = "wasm")]
impl crate::AppView {
    pub(crate) fn composition_overlay_surface(&self) -> Option<gpui_kit::CompositionSurfaceId> {
        None
    }

    pub(crate) fn composition_enabled(&self) -> bool {
        false
    }

    pub(crate) fn compose_overlay(&self, child: gpui_kit::AnyElement) -> gpui_kit::AnyElement {
        child
    }

    pub(crate) fn compose_overlay_opt<T: gpui_kit::IntoElement>(
        &self,
        child: Option<T>,
    ) -> Option<gpui_kit::AnyElement> {
        child.map(|child| child.into_any_element())
    }

    pub(crate) fn compose_overlay_children(
        &self,
        children: Vec<gpui_kit::AnyElement>,
    ) -> Option<gpui_kit::AnyElement> {
        if children.is_empty() {
            return None;
        }
        Some(
            gpui_kit::div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .children(children)
                .into_any_element(),
        )
    }
}
