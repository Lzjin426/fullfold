//! macOS 焦点守卫回归：必须由 AppKit 窗口事件级监视器兜底，不能只依赖 GPUI
//! `capture_any_mouse_down`（其在 `.occlude()` 区域会被 GPUI hitbox 截断）。

const FOCUS_GUARD_SRC: &str = include_str!("../src/platform/macos_focus.rs");
const WINDOW_RENDER_SRC: &str = include_str!("../src/app/window_render.rs");
const RUN_SRC: &str = include_str!("../src/app/run.rs");

#[test]
fn macos_focus_guard_installs_appkit_event_monitor_and_removes_it() {
    assert!(
        FOCUS_GUARD_SRC.contains("addLocalMonitorForEventsMatchingMask:"),
        "必须安装 AppKit 窗口事件级本地监视器（NSEvent addLocalMonitorForEventsMatchingMask）"
    );
    assert!(
        FOCUS_GUARD_SRC.contains("removeMonitor:"),
        "监视器令牌必须可移除，不能泄漏"
    );
    assert!(
        FOCUS_GUARD_SRC.contains("hitTest: point"),
        "命中判定必须使用 AppKit hitTest:（覆盖 .occlude() 区域）"
    );
    assert!(
        FOCUS_GUARD_SRC.contains("firstResponder") && FOCUS_GUARD_SRC.contains("makeFirstResponder"),
        "必须检查并归还 firstResponder 给 GPUIView"
    );
    assert!(
        RUN_SRC.contains("install_focus_monitor"),
        "应用启动时必须安装 AppKit 焦点监视器"
    );
    assert!(
        RUN_SRC.contains("focus_monitor_guard"),
        "应用退出路径必须持有移除守卫"
    );
}

#[test]
fn window_render_no_longer_relies_on_gpui_capture_mouse_down_guard() {
    assert!(
        !WINDOW_RENDER_SRC.contains("capture_any_mouse_down"),
        "根级 capture_any_mouse_down 依赖 GPUI hitbox，在 .occlude() 区域失效，必须移除"
    );
    assert!(
        !WINDOW_RENDER_SRC.contains("ensure_gpui_first_responder"),
        "不应保留依赖 GPUI 命中链的焦点守卫调用"
    );
}
