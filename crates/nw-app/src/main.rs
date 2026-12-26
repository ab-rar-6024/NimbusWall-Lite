//! NimbusWall Lite — Native Windows Live Wallpaper Application.
//!
//! Living wallpapers. Minimal footprint.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod controller;
#[cfg(windows)]
mod motion;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod ui;

#[cfg(not(windows))]
fn main() {
    eprintln!("NimbusWall Lite is a native Windows application (compile on Windows x64).");
}

#[cfg(windows)]
mod app_win {
    use nw_core::config::PerformanceMode;
    use nw_core::logging::{self, LogLevel};
    use nw_core::paths::AppPaths;
    use nw_core::{log_info, log_warn};
    use nw_win32::com::{ComGuard, MediaFoundationGuard};
    use nw_win32::player::WM_APP_MEDIA_EVENT;
    use nw_win32::power_win::PowerNotifications;
    use nw_win32::single_instance::{is_registered_msg, SingleInstanceGuard};
    use nw_win32::to_wide_null;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        GetWindowLongPtrW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
        SetWindowLongPtrW, TranslateMessage, GWLP_USERDATA, MSG, PBT_APMRESUMEAUTOMATIC,
        PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE, WM_COMMAND, WM_DESTROY,
        WM_DISPLAYCHANGE, WM_DPICHANGED, WM_LBUTTONDBLCLK, WM_POWERBROADCAST, WM_RBUTTONUP,
        WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TRANSPARENT, WS_POPUP, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
    };

    use crate::controller::{
        AppController, TIMER_PERF_UI, TIMER_POWER_POLL, TIMER_VIDEO_TICK, WM_APP_NET_EVENT,
    };
    use crate::tray::{
        TrayIcon, CMD_TRAY_CHANGE, CMD_TRAY_DEEP_SUSPEND, CMD_TRAY_EXIT, CMD_TRAY_MODE_AUTO,
        CMD_TRAY_MODE_BALANCED, CMD_TRAY_MODE_ECO, CMD_TRAY_MODE_QUALITY, CMD_TRAY_MODE_ULTRA,
        CMD_TRAY_MODE_ULTRA_ECO, CMD_TRAY_OPEN, CMD_TRAY_PAUSE, CMD_TRAY_RESUME, CMD_TRAY_STOP,
        WM_TRAY_CALLBACK,
    };
    use crate::ui::{
        is_metrics_page_active, open_or_focus_settings, refresh_metrics_only, refresh_open_settings,
    };

    const MAIN_CLASS: &str = "NimbusWallLite.ControllerWindow";
    const WALLPAPER_CLASS: &str = "NimbusWallLite.WallpaperHost";

    struct AppShell {
        ctrl: AppController,
        tray: TrayIcon,
        wake_msg: u32,
        taskbar_created_msg: u32,
    }

    pub fn run() {
        // Enable crisp per-monitor DPI scaling before creating any windows.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }

        let paths = AppPaths::default_user_paths();
        let _ = paths.ensure_dirs();
        logging::init(&paths.log_file, LogLevel::Info);

        let arg_minimized = std::env::args().any(|a| a == "--minimized");
        let arg_show = std::env::args().any(|a| a == "--show");
        let arg_motion_pack: Option<std::path::PathBuf> = {
            let mut it = std::env::args().skip(1);
            let mut found = None;
            while let Some(a) = it.next() {
                if a == "--motion-pack" {
                    found = it.next().map(std::path::PathBuf::from);
                    break;
                }
            }
            found
        };
        let arg_backend: nw_win32::player::PlayerBackend = {
            let mut it = std::env::args().skip(1);
            let mut b = nw_win32::player::PlayerBackend::HwndRender;
            while let Some(a) = it.next() {
                if a == "--backend" {
                    if let Some(val) = it.next() {
                        b = nw_win32::player::PlayerBackend::from_cli(&val);
                    }
                    break;
                }
            }
            b
        };
        let notify_existing = arg_show || (!arg_minimized && arg_motion_pack.is_none());

        let Ok(Some(instance_guard)) =
            SingleInstanceGuard::try_acquire_with_notify(notify_existing)
        else {
            log_info!(
                "app",
                "Another instance is already running (notify_existing={notify_existing}); exiting"
            );
            return;
        };

        let _com = match ComGuard::init_sta() {
            Ok(g) => g,
            Err(e) => {
                log_warn!("com", "COM initialization failed: {e}");
                return;
            }
        };
        let _mf = match MediaFoundationGuard::startup() {
            Ok(g) => g,
            Err(e) => {
                log_warn!("mf", "Media Foundation startup failed: {e}");
                return;
            }
        };

        let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        let main_cls = to_wide_null(MAIN_CLASS);
        let wp_cls = to_wide_null(WALLPAPER_CLASS);

        unsafe {
            let _ = RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(main_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: PCWSTR(main_cls.as_ptr()),
                ..Default::default()
            });
            let _ = RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(wallpaper_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: PCWSTR(wp_cls.as_ptr()),
                ..Default::default()
            });
        }

        let main_hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                PCWSTR(main_cls.as_ptr()),
                PCWSTR(to_wide_null("NimbusWallLiteController").as_ptr()),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                hinst,
                None,
            )
        }
        .unwrap_or_default();

        let wp_hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                PCWSTR(wp_cls.as_ptr()),
                PCWSTR(to_wide_null("NimbusWallLiteSurface").as_ptr()),
                WS_POPUP,
                0,
                0,
                1280,
                720,
                None,
                None,
                hinst,
                None,
            )
        }
        .unwrap_or_default();

        let _power_notifications = PowerNotifications::register(main_hwnd);
        let taskbar_created_msg =
            unsafe { RegisterWindowMessageW(PCWSTR(to_wide_null("TaskbarCreated").as_ptr())) };

        let mut ctrl = AppController::new(main_hwnd, wp_hwnd);
        ctrl.player_backend = arg_backend;
        let start_minimized = if arg_show {
            false
        } else if arg_minimized {
            true
        } else {
            ctrl.config.start_minimized
        };
        let tray = TrayIcon::new(main_hwnd);

        let shell = Box::new(AppShell {
            ctrl,
            tray,
            wake_msg: instance_guard.wake_message,
            taskbar_created_msg,
        });
        let raw = Box::into_raw(shell);
        unsafe {
            SetWindowLongPtrW(main_hwnd, GWLP_USERDATA, raw as isize);
            if let Some(ref pack_dir) = arg_motion_pack {
                (*raw).ctrl.play_motion_pack(pack_dir);
            } else {
                (*raw).ctrl.initialize_desktop_and_player();
            }
            if !start_minimized {
                open_or_focus_settings(&mut (*raw).ctrl, 0);
            }
        }

        log_info!("app", "NimbusWall Lite started");

        // Event-driven Win32 message loop (zero busy-wait polling).
        let mut msg = MSG::default();
        unsafe {
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        // Deterministic cleanup of controller, media engine, desktop host, and tray icon.
        unsafe {
            let shell_ptr = GetWindowLongPtrW(main_hwnd, GWLP_USERDATA) as *mut AppShell;
            if !shell_ptr.is_null() {
                let mut shell = Box::from_raw(shell_ptr);
                SetWindowLongPtrW(main_hwnd, GWLP_USERDATA, 0);
                shell.ctrl.cleanup_on_exit();
                drop(shell);
            }
            let _ = DestroyWindow(wp_hwnd);
            let _ = DestroyWindow(main_hwnd);
        }
        drop(instance_guard);
    }

    unsafe extern "system" fn wallpaper_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    unsafe extern "system" fn main_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppShell;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let shell = &mut *ptr;

        if is_registered_msg(msg, shell.wake_msg) {
            open_or_focus_settings(&mut shell.ctrl, 0);
            return LRESULT(0);
        }
        if is_registered_msg(msg, shell.taskbar_created_msg) {
            shell.tray.add();
            shell.ctrl.handle_explorer_restart();
            return LRESULT(0);
        }

        match msg {
            WM_TIMER => {
                match wparam.0 {
                    TIMER_VIDEO_TICK => shell.ctrl.on_video_tick(),
                    TIMER_POWER_POLL => shell.ctrl.on_power_poll(),
                    TIMER_PERF_UI if is_metrics_page_active(&shell.ctrl) => {
                        shell.ctrl.push_metrics_sample(true);
                        refresh_metrics_only(&mut shell.ctrl);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_APP_MEDIA_EVENT => {
                shell
                    .ctrl
                    .handle_media_event(wparam.0 as u32, lparam.0 as usize);
                refresh_open_settings(&mut shell.ctrl);
                LRESULT(0)
            }
            WM_APP_NET_EVENT => {
                shell.ctrl.drain_net_events();
                refresh_open_settings(&mut shell.ctrl);
                LRESULT(0)
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                shell.ctrl.handle_display_change();
                LRESULT(0)
            }
            WM_POWERBROADCAST => {
                match wparam.0 as u32 {
                    PBT_APMSUSPEND => {
                        shell.ctrl.power_snap.system_sleeping = true;
                        shell.ctrl.evaluate_power_now(true);
                    }
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
                        shell.ctrl.power_snap.system_sleeping = false;
                        shell.ctrl.evaluate_power_now(true);
                    }
                    PBT_POWERSETTINGCHANGE => {
                        PowerNotifications::apply_power_setting_change(
                            lparam.0,
                            &mut shell.ctrl.power_snap,
                        );
                        shell.ctrl.evaluate_power_now(false);
                    }
                    _ => {}
                }
                LRESULT(1)
            }
            WM_WTSSESSION_CHANGE => {
                match wparam.0 as u32 {
                    WTS_SESSION_LOCK => {
                        shell.ctrl.power_snap.session_locked = true;
                        shell.ctrl.evaluate_power_now(true);
                    }
                    WTS_SESSION_UNLOCK => {
                        shell.ctrl.power_snap.session_locked = false;
                        shell.ctrl.evaluate_power_now(true);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_TRAY_CALLBACK => {
                let mouse_msg = (lparam.0 & 0xFFFF) as u32;
                if mouse_msg == WM_RBUTTONUP {
                    shell.tray.show_menu(shell.ctrl.config.performance_mode);
                } else if mouse_msg == WM_LBUTTONDBLCLK {
                    open_or_focus_settings(&mut shell.ctrl, 0);
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                match wparam.0 & 0xFFFF {
                    CMD_TRAY_OPEN => open_or_focus_settings(&mut shell.ctrl, 0),
                    CMD_TRAY_CHANGE => open_or_focus_settings(&mut shell.ctrl, 2),
                    CMD_TRAY_PAUSE => shell.ctrl.pause_by_user(),
                    CMD_TRAY_DEEP_SUSPEND => shell.ctrl.deep_suspend_by_user(),
                    CMD_TRAY_RESUME => shell.ctrl.resume_by_user(),
                    CMD_TRAY_STOP => shell.ctrl.stop_playback(),
                    CMD_TRAY_MODE_AUTO => shell
                        .ctrl
                        .set_performance_mode(PerformanceMode::AutoEfficiency),
                    CMD_TRAY_MODE_ULTRA_ECO => {
                        shell.ctrl.set_performance_mode(PerformanceMode::UltraEco)
                    }
                    CMD_TRAY_MODE_ECO => shell.ctrl.set_performance_mode(PerformanceMode::Eco),
                    CMD_TRAY_MODE_BALANCED => {
                        shell.ctrl.set_performance_mode(PerformanceMode::Balanced)
                    }
                    CMD_TRAY_MODE_QUALITY => {
                        shell.ctrl.set_performance_mode(PerformanceMode::Quality)
                    }
                    CMD_TRAY_MODE_ULTRA => shell.ctrl.set_performance_mode(PerformanceMode::Ultra),
                    CMD_TRAY_EXIT => {
                        if !shell.ctrl.settings_hwnd.0.is_null() {
                            let _ = DestroyWindow(shell.ctrl.settings_hwnd);
                        }
                        shell.ctrl.cleanup_on_exit();
                        PostQuitMessage(0);
                    }
                    _ => {}
                }
                refresh_open_settings(&mut shell.ctrl);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

#[cfg(windows)]
fn main() {
    app_win::run();
}
