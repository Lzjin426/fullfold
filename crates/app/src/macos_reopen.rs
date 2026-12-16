//! macOS Dock 重开恢复：最小化、⌘H 隐藏或关窗（红叉 / ⌘W）后点击 Dock 图标 /
//! 再次双击 .app 时，把既有 GPUI 窗口搬回桌面并置前，或在无可用主窗时重建主窗口。
//!
//! gpui-pre 0.3.15 已在 macOS delegate 上实现
//! `applicationShouldHandleReopen:hasVisibleWindows:`（gpui-pre-macos `platform.rs`
//! 的 `should_handle_reopen`），但只有应用通过 `Application::on_reopen`
//! （gpui-pre `app.rs`）注册了回调才会被通知，且回调仅在 `hasVisibleWindows=NO`
//! 时触发；delegate 随后只返回 YES，不会替应用恢复窗口，而 AppKit 对非文档型
//! 应用也不会自动 `deminiaturize`。
//!
//! 两条核心约束：
//! 1. **严禁直接遍历 `[NSApplication sharedApplication].windows`**：AppKit/TextInputUI
//!    会在该数组中维护隐藏的内部 `NSWindow`（如 `500×500` 的透明无名窗与菜单栏辅助窗）；
//!    对它们调用 `makeKeyAndOrderFront:` 会把透明空窗强行拉上屏幕，继而永久令
//!    `hasVisibleWindows=YES` 毒化 `on_reopen`，导致最小化的主窗口再也无法恢复。
//!    这里只通过 GPUI 自身登记的 `cx.windows()` 定位目标窗口，并叠加
//!    `isKindOfClass: GPUIWindow` 防御校验。
//! 2. **严禁在 `on_reopen` 的 `&mut App` / `handle.update` 借用内同步发 AppKit 恢复或激活**：
//!    `unhide:` / `deminiaturize:` / `makeKeyAndOrderFront:` / `activateIgnoringOtherApps:`
//!    会同步触发 `windowDidBecomeKey` / `display_layer` 等 delegate 回调重入 GPUI
//!    `AppCell::try_borrow_mut()` 导致 `already mutably borrowed` 与丢帧。必须仅在借用内
//!    `retain` 目标 `NSWindow`，脱离借用后由 `foreground_executor().spawn(...)` 在下一拍主线程
//!    无 `App` 借用状态下执行 AppKit 恢复与激活。

/// Dock 重开时的整体分流策略。
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReopenPlan {
    /// 至少存在一个有效的 `GPUIWindow`：脱离 `App` 借用后解除隐藏并恢复既有主窗。
    RestoreExisting,
    /// 没有任何可恢复的有效 `GPUIWindow`（无窗口，或过滤后有效主窗为 0）：重建主窗口。
    OpenNewMainWindow,
}

/// 根据过滤后实际可恢复的有效 `GPUIWindow` 数量判定 Dock 重开策略。
///
/// 即使 `cx.windows()` 非空（例如仅剩非主窗的 `GPUIPanel`），只要过滤后有效
/// `GPUIWindow` 为 0，也必须回退到 `OpenNewMainWindow`，避免点 Dock 无反应。
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn plan_reopen(valid_gpui_window_count: usize) -> ReopenPlan {
    if valid_gpui_window_count == 0 {
        ReopenPlan::OpenNewMainWindow
    } else {
        ReopenPlan::RestoreExisting
    }
}

/// Dock 重开时单个原生窗口的恢复动作。
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowRestoreAction {
    /// 最小化窗口要先 `deminiaturize:` 才能重新出现在桌面。
    pub deminiaturize: bool,
    /// 仅对属于 GPUI 的窗口执行 `makeKeyAndOrderFront:` 置前。
    pub order_front: bool,
}

/// 判定 Dock 重开时对单个原生窗口的恢复动作。
///
/// - 非 `GPUIWindow`（如 AppKit/TextInputUI 内部隐藏 `500×500` 透明窗）：一律拒绝操作；
/// - 最小化的 `GPUIWindow`：先 `deminiaturize:` 再 `makeKeyAndOrderFront:`；
/// - 未最小化的 `GPUIWindow`（如 ⌘H 隐藏）：仅 `makeKeyAndOrderFront:`。
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn window_restore_action(is_gpui_window: bool, minimized: bool) -> WindowRestoreAction {
    if !is_gpui_window {
        return WindowRestoreAction {
            deminiaturize: false,
            order_front: false,
        };
    }
    WindowRestoreAction {
        deminiaturize: minimized,
        order_front: true,
    }
}

#[cfg(target_os = "macos")]
#[allow(unexpected_cfgs)] // objc 宏内部的 `cfg(feature = "cargo-clippy")` 不是本 crate 的 feature
mod native {
    use super::{plan_reopen, window_restore_action, ReopenPlan};
    use gpui_kit::{AnyWindowHandle, App, Application, Window};
    use objc::rc::autoreleasepool;
    use objc::runtime::{Class, Object, BOOL, YES};
    use objc::{class, msg_send, sel, sel_impl};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// 主线程独占的已 `retain` 原生 `NSWindow` 句柄，离开作用域自动 `release`。
    struct RetainedWindow(*mut Object);

    impl RetainedWindow {
        unsafe fn retain(ptr: *mut Object) -> Option<Self> {
            if ptr.is_null() {
                return None;
            }
            let retained: *mut Object = msg_send![ptr, retain];
            if retained.is_null() {
                None
            } else {
                Some(Self(retained))
            }
        }

        fn as_ptr(&self) -> *mut Object {
            self.0
        }
    }

    impl Drop for RetainedWindow {
        fn drop(&mut self) {
            unsafe {
                let _: () = msg_send![self.0, release];
            }
        }
    }

    /// 在应用启动时注册 Dock 重开处理器（不替换 gpui-pre 已安装的
    /// `NSApplicationDelegate`，只挂接通告回调，不破坏原 delegate 链）。
    pub fn install(app: &Application) {
        app.on_reopen(|cx| {
            handle_reopen(cx);
        });
    }

    fn handle_reopen(cx: &mut App) {
        // 仅在 App 借用内做只读收集并 retain 有效 GPUIWindow，不发任何会触发
        // AppKit delegate 同步重入 GPUI 的消息。
        let mut targets: Vec<(AnyWindowHandle, RetainedWindow)> = Vec::new();
        for handle in cx.windows() {
            let retained = handle
                .update(cx, |_, window, _| retain_gpui_window(window))
                .ok()
                .flatten();
            if let Some(win) = retained {
                targets.push((handle, win));
            }
        }

        match plan_reopen(targets.len()) {
            ReopenPlan::OpenNewMainWindow => {
                // open_window 在 0.3.0 起为异步任务：必须先离开 `&mut App` 借用，
                // 再等窗口创建完成，最后在主线程下一拍解除隐藏并激活应用，避免重入。
                let opened = crate::app::run::open_main_window(cx);
                cx.foreground_executor()
                    .spawn(async move {
                        if let Err(err) = opened.await {
                            crate::logging::line(
                                "ERROR",
                                &format!("macos reopen: 打开主窗口失败：{err}"),
                            );
                        }
                        autoreleasepool(|| {
                            unhide_app();
                            activate_app();
                        });
                    })
                    .detach();
            }
            ReopenPlan::RestoreExisting => {
                let async_app = cx.to_async();
                // 脱离 `on_reopen` 的 `AppCell` 可变借用后，在下一拍主线程上执行所有 AppKit 恢复与激活。
                cx.foreground_executor()
                    .spawn(async move {
                        // 先短借用核对哪些句柄仍存活，防止这 1 拍内窗口刚好关闭；
                        // `update` 返回后 `AppCell` 借用即释放。
                        let alive = async_app.update(|cx| cx.windows());
                        let mut live_targets: Vec<RetainedWindow> = Vec::new();
                        let mut stale_targets: Vec<RetainedWindow> = Vec::new();
                        for (handle, win) in targets {
                            if alive.contains(&handle) {
                                live_targets.push(win);
                            } else {
                                stale_targets.push(win);
                            }
                        }
                        if !stale_targets.is_empty() {
                            autoreleasepool(|| drop(stale_targets));
                        }

                        match plan_reopen(live_targets.len()) {
                            ReopenPlan::OpenNewMainWindow => {
                                let opened = async_app.update(|cx| {
                                    if cx.windows().is_empty() {
                                        Some(crate::app::run::open_main_window(cx))
                                    } else {
                                        None
                                    }
                                });
                                if let Some(opened) = opened {
                                    if let Err(err) = opened.await {
                                        crate::logging::line(
                                            "ERROR",
                                            &format!("macos reopen: 打开主窗口失败：{err}"),
                                        );
                                    }
                                }
                                autoreleasepool(|| {
                                    unhide_app();
                                    activate_app();
                                });
                            }
                            ReopenPlan::RestoreExisting => {
                                autoreleasepool(|| {
                                    unhide_app();
                                    for target in &live_targets {
                                        restore_retained_window(target.as_ptr());
                                    }
                                    activate_app();
                                    drop(live_targets);
                                });
                            }
                        }
                    })
                    .detach();
            }
        }
    }

    pub(crate) fn app_is_active() -> bool {
        unsafe {
            let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
            let is_active: BOOL = msg_send![app, isActive];
            is_active == YES
        }
    }

    pub(crate) fn set_main_window_visible(window: &Window, cx: &App, visible: bool) {
        let Some(target) = retain_gpui_window(window) else { return; };
        let handle = window.window_handle();
        let async_app = cx.to_async();
        cx.foreground_executor().spawn(async move {
            if !async_app.update(|cx| cx.windows().contains(&handle)) {
                return;
            }
            autoreleasepool(|| {
                if visible {
                    unhide_app();
                    restore_retained_window(target.as_ptr());
                    activate_app();
                } else {
                    unsafe {
                        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
                        let nil = std::ptr::null_mut::<Object>();
                        let _: () = msg_send![app, hide: nil];
                    }
                }
            });
        }).detach();
    }

    /// 经由 GPUI `Window` 的 `HasWindowHandle` 精准取出所属 `NSWindow` 并校验其属于
    /// `GPUIWindow`，通过后返回已 `retain` 的句柄（不做任何状态变更）。
    fn retain_gpui_window(window: &Window) -> Option<RetainedWindow> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };
        let gpui_window_class = Class::get("GPUIWindow")?;
        unsafe {
            let ns_view = handle.ns_view.as_ptr() as *mut Object;
            if ns_view.is_null() {
                return None;
            }
            let ns_window: *mut Object = msg_send![ns_view, window];
            if ns_window.is_null() {
                return None;
            }
            let is_gpui: BOOL = msg_send![ns_window, isKindOfClass: gpui_window_class];
            if is_gpui != YES {
                return None;
            }
            RetainedWindow::retain(ns_window)
        }
    }

    /// 解除应用级隐藏（⌘H），不触碰 `[NSApp windows]`。
    fn unhide_app() {
        unsafe {
            let ns_app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
            if ns_app.is_null() {
                return;
            }
            let nil = std::ptr::null_mut::<Object>();
            let _: () = msg_send![ns_app, unhide: nil];
        }
    }

    /// 直接在无 `AppCell` 借用的主线程上置前应用（与 `gpui-pre-macos` `activate(true)` 等价）。
    fn activate_app() {
        unsafe {
            let ns_app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
            if ns_app.is_null() {
                return;
            }
            let _: () = msg_send![ns_app, activateIgnoringOtherApps: YES];
        }
    }

    /// 在无 `AppCell` 借用的主线程上恢复单个已校验的 `GPUIWindow`。
    fn restore_retained_window(ns_window: *mut Object) {
        let Some(gpui_window_class) = Class::get("GPUIWindow") else {
            return;
        };
        unsafe {
            if ns_window.is_null() {
                return;
            }
            // 用 objc::runtime::BOOL 接 BOOL 返回值：x86_64 上是 i8、arm64 上是 bool，
            // 与 objc 0.2 的编码校验一致，避免 debug 构建在 Intel 上断言失败。
            let is_gpui: BOOL = msg_send![ns_window, isKindOfClass: gpui_window_class];
            let minimized: BOOL = msg_send![ns_window, isMiniaturized];
            let action = window_restore_action(is_gpui == YES, minimized == YES);
            let nil = std::ptr::null_mut::<Object>();
            if action.deminiaturize {
                let _: () = msg_send![ns_window, deminiaturize: nil];
            }
            if action.order_front {
                let _: () = msg_send![ns_window, makeKeyAndOrderFront: nil];
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub use native::install;

#[cfg(target_os = "macos")]
pub(crate) use native::{app_is_active, set_main_window_visible};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimized_gpui_window_is_deminiaturized_then_fronted() {
        let action = window_restore_action(true, true);
        assert!(
            action.deminiaturize,
            "最小化的 GPUI 窗口必须先 deminiaturize 才能重新出现在桌面"
        );
        assert!(action.order_front, "恢复的 GPUI 窗口必须置前");
    }

    #[test]
    fn hidden_non_minimized_gpui_window_is_only_brought_front() {
        let action = window_restore_action(true, false);
        assert!(!action.deminiaturize, "未最小化窗口不需要 deminiaturize");
        assert!(action.order_front, "隐藏的既有 GPUI 窗口仍需置前");
    }

    #[test]
    fn non_gpui_system_window_is_never_restored_or_fronted() {
        for minimized in [false, true] {
            let action = window_restore_action(false, minimized);
            assert!(
                !action.deminiaturize && !action.order_front,
                "系统内部非 GPUIWindow（如 500x500 透明辅助窗）绝不能被恢复或置前"
            );
        }
    }

    #[test]
    fn zero_valid_gpui_windows_falls_back_to_opening_new_main_window() {
        // 包含「cx.windows() 为空」「过滤非 GPUIWindow 后有效数为 0（如仅剩 GPUIPanel）」
        // 与「延后一拍期间所有窗口刚好关闭」三种回退场景。
        assert_eq!(plan_reopen(0), ReopenPlan::OpenNewMainWindow);
        assert_eq!(plan_reopen(1), ReopenPlan::RestoreExisting);
        assert_eq!(plan_reopen(2), ReopenPlan::RestoreExisting);
    }

    #[test]
    fn close_callback_uses_weak_entity_so_appview_can_drop() {
        let startup = include_str!("app/startup.rs");
        let idx = startup
            .find("on_window_should_close")
            .expect("startup.rs 应注册 on_window_should_close");
        let head = &startup[..idx];
        let recent: Vec<&str> = head.lines().rev().take(6).collect();
        let snippet = recent.join("\n");
        assert!(
            snippet.contains("cx.weak_entity()"),
            "on_window_should_close 前必须使用 cx.weak_entity()，避免强引用滞留 AppView 与僵尸桥"
        );
        assert!(
            !snippet.contains("cx.entity()"),
            "on_window_should_close 严禁捕获强引用 cx.entity()"
        );
    }
}
