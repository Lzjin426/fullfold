//! Desktop application entry point.

use crate::*;

pub fn run_desktop() {
    // 一次性 Dev 测试构建的手动“只看有无”开关：仅在精确传入专用参数时、
    // 且在任何日志/配置/GPUI/NSApplication 初始化之前无界面运行；正常启动绝不自动调用。
    #[cfg(all(fullfold_dev_edition, target_os = "macos"))]
    if crate::platform::apple_photos::headless_probe_requested(std::env::args().skip(1)) {
        println!("{}", crate::platform::apple_photos::headless_count_probe());
        std::process::exit(0);
    }
    // Windows 自动更新助手：以无窗口模式等待旧进程退出、静默运行安装包并处理结果。
    // 必须在日志/GPUI 初始化之前分流，避免助手进程创建窗口或写入界面日志。
    #[cfg(target_os = "windows")]
    if let Some(code) = update_install::windows_helper_entry() {
        std::process::exit(code);
    }
    // 最早阶段落盘日志：Windows GUI 子系统没有控制台，闪退只能靠这里留痕。
    logging::install();
    crash_report::store_pending(crash_report::begin_session(&logging::log_dir()));
    boot_perf::start();
    // 开发版 / 正式版身份：影响名称、系统标识、端口段、自动更新，以及配置/日志目录
    // （正式版 `fullfold` 不变，开发版 `fullfold-dev` 完全隔离）。
    let edition = edition::current();
    // gpui-driver 测试构建：FULLFOLD_DRIVER_SCALE=1.0 时让本线程的测试窗按 1.0 倍屏创建（仅进程内）。
    #[cfg(feature = "gpui-driver")]
    crate::platform::driver_scale::prepare_thread();
    let app = gpui_kit::application().with_assets(gpui_kit::assets::AllAssets);
    // macOS 焦点守卫在 app 运行期常驻，退出时由 Drop 移除；其它平台为空桩。
    let _focus_monitor_guard = crate::platform::focus_monitor_guard();

    // macOS：最小化 / ⌘H / 关窗后点 Dock 图标（或再次双击 .app）由系统发
    // applicationShouldHandleReopen，gpui-pre 只在应用注册 on_reopen 后才通告。
    // 不注册则窗口永远留在 Dock 或关窗后无法重开；其它平台无此事件，只有 install 收口 mac。
    #[cfg(target_os = "macos")]
    macos_reopen::install(&app);
    // 在 app.run 创建 GPUIApplicationDelegate 实例之前补可取消的正常退出钩子。
    crate::platform::quit_guard::install_platform_quit_hook();

    app.run(move |cx| {
        crate::platform::install_focus_monitor();
        crate::platform::quit_guard::register_runtime(cx.to_async());
        cx.intercept_keystrokes(|event, window, cx| {
            crate::app::exit_guard::intercept_app_quit_keystroke(event, window, cx);
        })
        .detach();
        gpui_kit::init(cx);
        crate::ui::update_dialog::install_key_bindings(cx);
        // macOS 顶部应用菜单：注册全局动作监听与原生菜单，窗口关闭到 Dock 后仍可用。
        crate::platform::app_menu::install(cx);
        // 进程级身份：只有开发版设置显式 AppUserModelID（Windows 任务栏/通知）；
        // 正式版保持系统按 exe 路径推导的隐式身份，与安装器快捷方式一致，避免固定任务栏后出现双图标。
        // macOS 的 Bundle ID 来自 Info.plist，这一步本来就是无操作。
        if edition.sets_explicit_aumid() {
            cx.set_app_identity(edition.bundle_id(), edition.app_name());
        }
        // KaTeX 字体只注册一次；正文公式排版依赖它。
        math::load_fonts(cx);
        apply_theme(ThemePref::Light, cx);

        super::shortcut_actions::install_system_hotkeys(cx, &settings::load());
        let opened = open_main_window(cx);
        let message = crate::i18n::t("无法打开窗口");
        cx.spawn(async move |_| {
            if let Err(err) = opened.await {
                crate::logging::line("ERROR", &format!("{message}: {err}"));
            }
        })
        .detach();
    });
    crash_report::end_session(&logging::log_dir());
}

struct OpeningMainWindow;

impl gpui_kit::Global for OpeningMainWindow {}

#[derive(Clone)]
pub(crate) struct MainWindow {
    pub(crate) handle: AnyWindowHandle,
    pub(crate) view: gpui_kit::WeakEntity<AppView>,
}

impl gpui_kit::Global for MainWindow {}

pub(crate) fn main_window(cx: &App) -> Option<MainWindow> {
    cx.try_global::<MainWindow>()
        .filter(|main| cx.windows().contains(&main.handle))
        .cloned()
}

/// 平台正常终止检查：交给主窗统一退出协调器，无主窗时直接放行。
pub(crate) fn handle_platform_termination(
    cx: &mut App,
) -> crate::platform::quit_guard::PlatformTerminateDecision {
    use crate::platform::quit_guard::PlatformTerminateDecision;
    let Some(main) = main_window(cx) else {
        return PlatformTerminateDecision::Allow;
    };
    main.handle
        .update(cx, |_, window, cx| {
            main.view
                .update(cx, |view, cx| {
                    view.handle_platform_terminate_request(window, cx)
                })
                .unwrap_or(PlatformTerminateDecision::Allow)
        })
        .unwrap_or(PlatformTerminateDecision::Allow)
}

/// Windows 可取消会话结束（WM_QUERYENDSESSION）：有保护项时返回 false 阻止关机/注销。
#[cfg(target_os = "windows")]
pub(crate) fn handle_windows_session_end(cx: &mut App) -> bool {
    let Some(main) = main_window(cx) else {
        return true;
    };
    main.handle
        .update(cx, |_, _window, cx| {
            main.view
                .update(cx, |view, cx| view.prepare_windows_session_end(cx))
                .unwrap_or(false)
        })
        .unwrap_or(false)
}

/// 原生应用菜单「退出」：先排到本次 effect flush 之后，再走主窗统一退出保护或直接退出。
///
/// 原生菜单全局 action 在窗口活跃时由 GPUI `Window::dispatch_action` 延后到该窗口的
/// `window.update` 内派发；此刻窗口已从 App 窗口表取走，同步 `handle.update` 只会得到
/// `window not found` 并静默丢失。`cx.defer` 在本次 effect flush 的下一拍执行，窗口已归位。
pub(crate) fn request_app_quit_from_menu(cx: &mut App) {
    cx.defer(|cx| {
        let Some(main) = main_window(cx) else {
            crate::platform::quit_guard::request_app_terminate(cx);
            return;
        };
        let _ = main.handle.update(cx, |_, window, cx| {
            let _ = main.view.update(cx, |view, cx| {
                view.request_app_quit(window, cx);
            });
            crate::platform::shortcut_window::set_main_window_visible(window, cx, true, None);
        });
    });
}

/// 原生应用菜单（macOS）触发的命令：窗口关闭到 Dock 时先重建主窗再执行。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MainMenuCommand {
    OpenSettings(crate::ui::settings_modal::SettingsTab),
    CheckUpdates,
}

/// 菜单命令落到 AppView 的纯映射：确定要打开的设置页与是否发起手动检查。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MainMenuEffect {
    pub open_settings: Option<crate::ui::settings_modal::SettingsTab>,
    pub manual_update_check: bool,
}

pub(crate) fn main_menu_effect(command: MainMenuCommand) -> MainMenuEffect {
    match command {
        MainMenuCommand::OpenSettings(tab) => MainMenuEffect {
            open_settings: Some(tab),
            manual_update_check: false,
        },
        MainMenuCommand::CheckUpdates => MainMenuEffect {
            // 直接检查并就地反馈：不自动跳设置关于页，保留当前页签/选区/滚动/搜索。
            open_settings: None,
            manual_update_check: true,
        },
    }
}

/// 原生菜单命令进入主窗 update 的时机计划。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MainMenuDispatchPlan {
    /// 已有主窗：等本次 effect flush（窗口归位）后再进主窗执行，绝不套娃 update 同窗。
    DeferThenApplyToWindow,
    /// 无主窗（关窗到 Dock）：重建主窗完成后执行。
    ReopenThenApply,
}

pub(crate) fn plan_main_menu_dispatch(has_main_window: bool) -> MainMenuDispatchPlan {
    if has_main_window {
        MainMenuDispatchPlan::DeferThenApplyToWindow
    } else {
        MainMenuDispatchPlan::ReopenThenApply
    }
}

/// 把菜单命令交给主窗口：已有主窗时延后一拍执行；没有主窗时重建后执行。
pub(crate) fn dispatch_main_menu_command(cx: &mut App, command: MainMenuCommand) {
    match plan_main_menu_dispatch(main_window(cx).is_some()) {
        MainMenuDispatchPlan::DeferThenApplyToWindow => {
            cx.defer(move |cx| {
                if let Some(main) = main_window(cx) {
                    apply_main_menu_command(cx, main, command);
                } else {
                    reopen_then_apply_main_menu_command(cx, command);
                }
            });
        }
        MainMenuDispatchPlan::ReopenThenApply => {
            reopen_then_apply_main_menu_command(cx, command);
        }
    }
}

fn reopen_then_apply_main_menu_command(cx: &mut App, command: MainMenuCommand) {
    let opened = open_main_window(cx);
    cx.spawn(async move |cx| {
        if opened.await.is_err() {
            return;
        }
        cx.update(|cx| {
            if let Some(main) = main_window(cx) {
                apply_main_menu_command(cx, main, command);
            }
        });
    })
    .detach();
}

fn apply_main_menu_command(cx: &mut App, main: MainWindow, command: MainMenuCommand) {
    let effect = main_menu_effect(command);
    let result = main.handle.update(cx, |_, window, cx| {
        let _ = main.view.update(cx, |view, cx| {
            if let Some(tab) = effect.open_settings {
                view.open_settings(tab, cx);
            }
            if effect.manual_update_check {
                view.check_updates_from_menu(cx);
            }
            // 从 Dock / 后台隐藏状态点击菜单打开设置/触发检查时，恢复并置前主窗。
            crate::platform::shortcut_window::set_main_window_visible(window, cx, true, None);
        });
    });
    if let Err(error) = result {
        crate::logging::line("warn", &format!("main menu command dropped: {error}"));
    }
}

/// 打开主窗口（首次启动与 macOS 关窗后点 Dock 重开共用）。
///
/// 仅包含窗口配置与 `AppView` 创建，绝不重复执行进程级初始化（日志、字体、
/// `gpui_kit::init`、AUMID）；每次调用都重新读取最新持久化设置与窗口位置。
pub(crate) fn open_main_window(cx: &mut App) -> gpui_kit::Task<std::result::Result<(), String>> {
    open_main_window_with_focus(cx, true)
}

pub(super) fn open_main_window_with_focus(
    cx: &mut App,
    focus: bool,
) -> gpui_kit::Task<std::result::Result<(), String>> {
    if main_window(cx).is_some() || cx.has_global::<OpeningMainWindow>() {
        return gpui_kit::Task::ready(Ok(()));
    }
    cx.set_global(OpeningMainWindow);
    let edition = edition::current();
    // 窗口创建前应用持久化的「透明玻璃效果」，决定初始 WindowBackgroundAppearance。
    let boot_settings = settings::load();
    palette::set_translucent_glass(boot_settings.translucent_glass);

    #[cfg(target_os = "macos")]
    let (titlebar, window_background, use_display_p3) = (
        Some(TitlebarOptions {
            // 透明标题栏不绘制文字，但原生窗口标题仍会出现在「窗口」菜单、
            // 调度中心与辅助功能里：开发版必须带 [DEV]。
            title: Some(edition.window_title().into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(16.), px(20.))),
        }),
        // 支持 macOS 26+ 原生 NSGlassEffectView 时使用 Transparent，避免旧 NSVisualEffectView 叠白冲淡液态玻璃；
        // 用户关闭「透明玻璃效果」时整个窗口退回不透明底色。
        if !boot_settings.translucent_glass {
            WindowBackgroundAppearance::Opaque
        } else if crate::native_glass::supported() {
            WindowBackgroundAppearance::Transparent
        } else {
            WindowBackgroundAppearance::Blurred
        },
        true,
    );

    #[cfg(not(target_os = "macos"))]
    let (titlebar, window_background, use_display_p3) = (
        Some(TitlebarOptions {
            title: Some(edition.window_title().into()),
            // Windows 自绘一体化顶栏：隐藏系统白色标题栏，保留 DWM 阴影与靠边分屏命中。
            appears_transparent: cfg!(target_os = "windows"),
            traffic_light_position: None,
        }),
        if crate::palette::glass_enabled() {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Opaque
        },
        false,
    );

    let win_size = if std::env::var("FULLFOLD_SHOWCASE_SCENE").is_ok() {
        size(px(1220.), px(762.))
    } else {
        size(px(1360.), px(860.))
    };
    // 窗口位置与尺寸：有保存值就按当前屏幕钳制恢复，否则居中。
    const MIN_WIN_W: f32 = 1040.0;
    const MIN_WIN_H: f32 = 660.0;
    let showcase = std::env::var("FULLFOLD_SHOWCASE_SCENE").is_ok();
    // 显示器可用区（已扣任务栏 / 菜单栏）与对应 DisplayId：恢复副屏坐标时
    // 必须把命中的那块屏一并交给 WindowOptions，否则 GPUI 会用主屏校验并丢弃保存值。
    let screens: Vec<(DisplayId, window_state::ScreenRect)> = if showcase {
        Vec::new()
    } else {
        cx.displays()
            .iter()
            .map(|d| {
                let b = d.visible_bounds();
                let (ox, oy) =
                    crate::platform::window_geometry::display_origin(d.id());
                (
                    d.id(),
                    window_state::ScreenRect::new(
                        ox + b.origin.x.as_f32(),
                        oy + b.origin.y.as_f32(),
                        b.size.width.as_f32(),
                        b.size.height.as_f32(),
                    ),
                )
            })
            .collect()
    };
    let rects: Vec<window_state::ScreenRect> = screens.iter().map(|(_, r)| *r).collect();
    let saved = if showcase {
        None
    } else {
        settings::window_bounds(&boot_settings).filter(|b| b.is_valid())
    };
    let (restored, screen_ix) = match saved {
        Some(saved) => window_state::clamp_bounds_on_screen(saved, &rects, MIN_WIN_W, MIN_WIN_H),
        None => (
            window_state::centered_bounds(
                &rects,
                win_size.width.as_f32(),
                win_size.height.as_f32(),
                MIN_WIN_W,
                MIN_WIN_H,
            ),
            if rects.is_empty() { None } else { Some(0) },
        ),
    };
    let window_bounds = if screens.is_empty() {
        WindowBounds::centered(None, win_size, cx)
    } else {
        // GPUI 的 macOS 窗口位置是所在屏幕局部坐标；恢复前减去目标屏原点。
        let (ox, oy) = screen_ix
            .and_then(|ix| screens.get(ix))
            .map(|(id, _)| crate::platform::window_geometry::display_origin(*id))
            .unwrap_or((0.0, 0.0));
        WindowBounds::Windowed(Bounds {
            origin: point(px(restored.x - ox), px(restored.y - oy)),
            size: size(px(restored.w), px(restored.h)),
        })
    };
    let window_options = WindowOptions {
        focus,
        window_bounds: Some(window_bounds),
        display_id: screen_ix.and_then(|ix| screens.get(ix).map(|(id, _)| *id)),
        window_min_size: Some(size(px(MIN_WIN_W), px(MIN_WIN_H))),
        titlebar,
        window_background,
        use_display_p3,
        ..Default::default()
    };

    let initial_logical = size(px(restored.w), px(restored.h));
    let opened = gpui_kit::open_window(window_options, cx, move |window, cx| {
        boot_perf::mark("window");
        if cx.has_global::<hotkey::Runtime>() {
            cx.global_mut::<hotkey::Runtime>().set_capture_window_open(true);
        }
        #[cfg(feature = "gpui-driver")]
        crate::platform::driver_scale::apply_to_window(window, initial_logical);
        #[cfg(not(feature = "gpui-driver"))]
        let _ = initial_logical;
        let view = cx.new(|cx| AppView::new(window, cx));
        cx.set_global(MainWindow { handle: window.window_handle(), view: view.downgrade() });
        view
    });
    cx.spawn(async move |cx| {
        let result = opened.await.map_err(|err| err.to_string());
        cx.update(|cx| {
            cx.remove_global::<OpeningMainWindow>();
        });
        result.map(|_| ())
    })
}

#[cfg(test)]
#[path = "../../tests/unit/menu_update_tests.rs"]
mod menu_update_tests;
