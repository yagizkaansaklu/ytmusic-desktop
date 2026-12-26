#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod discord_rpc;
mod i18n;
mod icon;
mod icon_bitmap;
mod ipc;
mod nav;
mod state;
mod tray;
#[cfg(unix)]
mod unix_instance;
#[cfg(windows)]
mod win32;

use std::time::Duration;

use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy};
use tao::window::{Theme, Window, WindowBuilder};
use tray_icon::TrayIconEvent;
use tray_icon::menu::MenuEvent;
use wry::{NewWindowResponse, PageLoadEvent, WebContext, WebView, WebViewBuilder};

#[cfg(target_os = "macos")]
use tao::platform::macos::WindowBuilderExtMacOS;
#[cfg(target_os = "linux")]
use tao::platform::unix::{WindowBuilderExtUnix, WindowExtUnix};
#[cfg(windows)]
use tao::platform::windows::{
    EventLoopBuilderExtWindows, WindowBuilderExtWindows, WindowExtWindows,
};
#[cfg(target_os = "linux")]
use wry::WebViewBuilderExtUnix;
#[cfg(windows)]
use wry::WebViewBuilderExtWindows;

use crate::discord_rpc::DiscordRpcHandle;
use crate::i18n::{UiStrings, detect_language};
use crate::ipc::{
    IpcCommand, SplashIpcCommand, parse_ipc_command_for_origin, parse_splash_ipc_command,
};
use crate::nav::{
    YTMUSIC_HOME_URL, is_auth_popup_url, should_allow_in_app, should_open_externally,
};
use crate::state::{AppState, MIN_LOGICAL_HEIGHT, MIN_LOGICAL_WIDTH, MonitorRect};
use crate::tray::{AppTray, TrayAction};

#[cfg(target_os = "windows")]
const CHROME_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) \
    AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";
#[cfg(target_os = "macos")]
const CHROME_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) \
    AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";
#[cfg(target_os = "linux")]
const CHROME_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) \
    AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";

const INJECT_CHROME_JS: &str = include_str!("inject.js");
const SPLASH_HTML: &str = include_str!("splash.html");

const SPLASH_LOGICAL_WIDTH: f64 = 460.0;
const SPLASH_LOGICAL_HEIGHT: f64 = 280.0;
const SPLASH_GRACE_TIMEOUT: Duration = Duration::from_millis(3100);
const SPLASH_HARD_TIMEOUT: Duration = Duration::from_millis(4500);

#[derive(Debug)]
enum UserEvent {
    Ipc(IpcCommand),
    SplashIpc(SplashIpcCommand),
    SplashGraceTimeout,
    SplashHardTimeout,
    TrayIcon(TrayIconEvent),
    TrayMenu(MenuEvent),
    TitleChanged(String),
    PageLoaded,
    NavigateInApp(String),
    ActivateFromSecondInstance,
}

/// Keeps the splash WebView strictly before its parent Window so Drop destroys
/// WebView2 cleanly before releasing the native HWND.
struct SplashHandle {
    webview: WebView,
    window: Window,
    anim_ready: bool,
    finishing: bool,
}

impl SplashHandle {
    fn trigger_fade_out(&mut self) {
        if self.finishing {
            return;
        }
        self.finishing = true;
        let _ = self
            .webview
            .evaluate_script("window.__ytmSplashFinish?.();");
    }
}

fn main() {
    #[cfg(windows)]
    let _single_instance = match win32::SingleInstanceGuard::acquire_or_activate_existing() {
        Some(guard) => guard,
        None => return,
    };
    #[cfg(unix)]
    let mut single_instance =
        match unix_instance::SingleInstanceGuard::acquire_or_activate_existing() {
            Some(guard) => guard,
            None => return,
        };

    let mut event_loop_builder = EventLoopBuilder::<UserEvent>::with_user_event();
    #[cfg(windows)]
    event_loop_builder.with_theme(Some(Theme::Dark));
    let event_loop = event_loop_builder.build();
    let proxy = event_loop.create_proxy();

    #[cfg(unix)]
    single_instance
        .start_activation_listener(proxy.clone(), || UserEvent::ActivateFromSecondInstance);

    let mut app_state = AppState::load();
    let primary_bounds = event_loop
        .primary_monitor()
        .map(|m| (m.position(), m.size()));
    let monitors: Vec<MonitorRect> = event_loop
        .available_monitors()
        .map(|m| {
            let pos = m.position();
            let size = m.size();
            let is_primary = primary_bounds.is_some_and(|(p, s)| p == pos && s == size);
            MonitorRect {
                x: pos.x,
                y: pos.y,
                width: size.width,
                height: size.height,
                scale_factor: m.scale_factor(),
                is_primary,
            }
        })
        .collect();
    app_state.clamp_to_monitors(&monitors);

    let webview_data_dir = AppState::webview_data_dir();
    let _ = std::fs::create_dir_all(&webview_data_dir);
    let mut web_context = WebContext::new(Some(webview_data_dir));

    // 1. Show the lightweight centered frameless splash screen immediately while
    //    the main YouTube Music window loads in the background.
    let mut splash = build_splash_screen(&event_loop, &mut web_context, &proxy);
    if splash.is_some() {
        spawn_splash_timers(proxy.clone());
    }

    // 2. Build the main YouTube Music window hidden until the splash finishes.
    let mut window_builder = WindowBuilder::new()
        .with_title("YouTube Music")
        .with_decorations(cfg!(target_os = "macos"))
        .with_resizable(true)
        .with_minimizable(true)
        .with_maximizable(true)
        .with_min_inner_size(LogicalSize::new(MIN_LOGICAL_WIDTH, MIN_LOGICAL_HEIGHT))
        .with_inner_size(PhysicalSize::new(app_state.width, app_state.height))
        .with_window_icon(icon::create_window_icon())
        .with_theme(Some(Theme::Dark))
        .with_visible(false);

    if let (Some(x), Some(y)) = (app_state.x, app_state.y) {
        window_builder = window_builder.with_position(PhysicalPosition::new(x, y));
    }

    #[cfg(windows)]
    {
        window_builder = window_builder
            .with_window_classname(win32::WINDOW_CLASS_NAME)
            .with_undecorated_shadow(true)
            .with_taskbar_icon(icon::create_taskbar_icon());
    }

    #[cfg(target_os = "macos")]
    {
        window_builder = window_builder
            .with_titlebar_transparent(true)
            .with_fullsize_content_view(true)
            .with_title_hidden(true);
    }

    let window = window_builder
        .build(&event_loop)
        .expect("failed to create main window");

    #[cfg(windows)]
    {
        let raw_hwnd = window.hwnd();
        win32::configure_frameless_dwm(raw_hwnd);
        win32::install_window_hook(raw_hwnd, proxy.clone(), || {
            UserEvent::ActivateFromSecondInstance
        });
    }

    let ipc_proxy = proxy.clone();
    let title_proxy = proxy.clone();
    let load_proxy = proxy.clone();
    let new_win_proxy = proxy.clone();

    let webview_builder = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_url(YTMUSIC_HOME_URL)
        .with_user_agent(CHROME_USER_AGENT)
        .with_background_color((3, 3, 3, 255))
        .with_autoplay(true)
        .with_clipboard(true)
        .with_hotkeys_zoom(true)
        .with_initialization_script(INJECT_CHROME_JS)
        .with_ipc_handler(move |req| {
            let origin = req.uri().to_string();
            if let Some(cmd) = parse_ipc_command_for_origin(&origin, req.body()) {
                let _ = ipc_proxy.send_event(UserEvent::Ipc(cmd));
            }
        })
        .with_navigation_handler(|url| {
            if should_allow_in_app(&url) {
                return true;
            }
            if should_open_externally(&url) {
                let _ = open::that_detached(&url);
            }
            false
        })
        .with_new_window_req_handler(move |url, _features| {
            if is_auth_popup_url(&url) {
                return NewWindowResponse::Allow;
            }
            if should_allow_in_app(&url) {
                let _ = new_win_proxy.send_event(UserEvent::NavigateInApp(url));
                return NewWindowResponse::Deny;
            }
            if should_open_externally(&url) {
                let _ = open::that_detached(&url);
            }
            NewWindowResponse::Deny
        })
        .with_document_title_changed_handler(move |title| {
            let _ = title_proxy.send_event(UserEvent::TitleChanged(title));
        })
        .with_on_page_load_handler(move |event, url| {
            if matches!(event, PageLoadEvent::Finished) && !url.eq_ignore_ascii_case("about:blank")
            {
                let _ = load_proxy.send_event(UserEvent::PageLoaded);
            }
        });

    #[cfg(windows)]
    let webview_builder = webview_builder.with_theme(wry::Theme::Dark);

    #[cfg(target_os = "linux")]
    let webview = webview_builder
        .build_gtk(window.default_vbox().expect("missing GTK vbox"))
        .expect("failed to create WebKitGTK instance");
    #[cfg(not(target_os = "linux"))]
    let webview = webview_builder
        .build(&window)
        .expect("failed to create WebView instance");

    let ui_strings = detect_language().strings();

    let mut app_tray = AppTray::build(
        ui_strings,
        app_state.close_to_tray,
        app_state.discord_rpc,
        proxy.clone(),
        UserEvent::TrayIcon,
        UserEvent::TrayMenu,
    )
    .ok();

    let mut discord_rpc =
        DiscordRpcHandle::start(app_state.discord_rpc, ui_strings.rpc_listen_button);

    let main_window_id = window.id();
    let mut main_revealed = false;
    let mut main_page_loaded = false;
    let mut last_maximized = false;
    let mut is_focused = true;

    // Fallback: if splash creation failed for any reason, show main window immediately.
    if splash.is_none() {
        reveal_main_window(
            &window,
            &webview,
            &app_state,
            ui_strings,
            &mut splash,
            &mut main_revealed,
            &mut last_maximized,
        );
    }

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        // Keep WebContext alive for the full lifetime of both WebViews.
        let _ = &web_context;

        match event {
            Event::UserEvent(user_event) => match user_event {
                UserEvent::Ipc(cmd) => match cmd {
                    IpcCommand::Minimize => {
                        window.set_minimized(true);
                    }
                    IpcCommand::Close => {
                        handle_close_request(
                            &window,
                            &mut app_state,
                            app_tray.is_some(),
                            control_flow,
                        );
                    }
                    IpcCommand::ToggleMaximize => {
                        let next = !window.is_maximized();
                        window.set_maximized(next);
                        last_maximized = next;
                        app_state.maximized = next;
                        sync_js_maximized(&webview, next);
                    }
                    IpcCommand::StartDrag => {
                        let _ = window.drag_window();
                    }
                    IpcCommand::StartResize(dir) => {
                        if !window.is_maximized() {
                            let _ = window.drag_resize_window(dir);
                        }
                    }
                    IpcCommand::MediaState(track) => {
                        discord_rpc.update(track);
                    }
                },
                UserEvent::SplashIpc(cmd) => match cmd {
                    SplashIpcCommand::AnimReady => {
                        if let Some(handle) = splash.as_mut() {
                            handle.anim_ready = true;
                            if main_page_loaded {
                                handle.trigger_fade_out();
                            }
                        }
                    }
                    SplashIpcCommand::Complete => {
                        reveal_main_window(
                            &window,
                            &webview,
                            &app_state,
                            ui_strings,
                            &mut splash,
                            &mut main_revealed,
                            &mut last_maximized,
                        );
                    }
                },
                UserEvent::SplashGraceTimeout => {
                    if let Some(handle) = splash.as_mut()
                        && handle.anim_ready
                    {
                        handle.trigger_fade_out();
                    }
                }
                UserEvent::SplashHardTimeout => {
                    reveal_main_window(
                        &window,
                        &webview,
                        &app_state,
                        ui_strings,
                        &mut splash,
                        &mut main_revealed,
                        &mut last_maximized,
                    );
                }
                UserEvent::TrayIcon(tray_event) => {
                    if let Some(tray) = app_tray.as_mut()
                        && let Some(action) = tray.handle_tray_event(&tray_event)
                    {
                        if !main_revealed {
                            reveal_main_window(
                                &window,
                                &webview,
                                &app_state,
                                ui_strings,
                                &mut splash,
                                &mut main_revealed,
                                &mut last_maximized,
                            );
                        }
                        handle_tray_action(
                            action,
                            &window,
                            &webview,
                            &mut app_state,
                            &discord_rpc,
                            control_flow,
                        );
                    }
                }
                UserEvent::TrayMenu(menu_event) => {
                    if let Some(tray) = app_tray.as_ref()
                        && let Some(action) = tray.handle_menu_event(&menu_event)
                    {
                        if !main_revealed && !matches!(action, TrayAction::Quit) {
                            reveal_main_window(
                                &window,
                                &webview,
                                &app_state,
                                ui_strings,
                                &mut splash,
                                &mut main_revealed,
                                &mut last_maximized,
                            );
                        }
                        handle_tray_action(
                            action,
                            &window,
                            &webview,
                            &mut app_state,
                            &discord_rpc,
                            control_flow,
                        );
                    }
                }
                UserEvent::TitleChanged(title) => {
                    window.set_title(&sanitize_window_title(&title));
                }
                UserEvent::PageLoaded => {
                    main_page_loaded = true;
                    sync_js_window_state(
                        &window,
                        &webview,
                        is_focused,
                        app_state.discord_rpc,
                        ui_strings,
                    );
                    if let Some(handle) = splash.as_mut()
                        && handle.anim_ready
                    {
                        handle.trigger_fade_out();
                    }
                }
                UserEvent::NavigateInApp(url) => {
                    let _ = webview.load_url(&url);
                }
                UserEvent::ActivateFromSecondInstance => {
                    if !main_revealed {
                        if let Some(handle) = splash.as_ref() {
                            show_and_focus_window(&handle.window);
                        } else {
                            reveal_main_window(
                                &window,
                                &webview,
                                &app_state,
                                ui_strings,
                                &mut splash,
                                &mut main_revealed,
                                &mut last_maximized,
                            );
                        }
                    } else {
                        show_and_focus_window(&window);
                    }
                }
            },
            Event::WindowEvent {
                window_id, event, ..
            } => {
                if window_id == main_window_id {
                    match event {
                        WindowEvent::CloseRequested => {
                            handle_close_request(
                                &window,
                                &mut app_state,
                                app_tray.is_some(),
                                control_flow,
                            );
                        }
                        WindowEvent::Resized(size) => {
                            if !main_revealed {
                                return;
                            }
                            let maximized = window.is_maximized();
                            if maximized != last_maximized {
                                last_maximized = maximized;
                                app_state.maximized = maximized;
                                sync_js_maximized(&webview, maximized);
                            }
                            if !maximized
                                && !window.is_minimized()
                                && size.width > 0
                                && size.height > 0
                            {
                                app_state.width = size.width;
                                app_state.height = size.height;
                            }
                        }
                        WindowEvent::Moved(pos) => {
                            if main_revealed && !window.is_maximized() && !window.is_minimized() {
                                app_state.x = Some(pos.x);
                                app_state.y = Some(pos.y);
                            }
                        }
                        WindowEvent::Focused(focused) => {
                            is_focused = focused;
                            sync_js_focused(&webview, focused);
                        }
                        _ => {}
                    }
                } else if matches!(event, WindowEvent::CloseRequested) {
                    // User closed the splash window directly (e.g. Alt+F4).
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::Reopen {
                has_visible_windows: false,
                ..
            } => {
                if !main_revealed {
                    reveal_main_window(
                        &window,
                        &webview,
                        &app_state,
                        ui_strings,
                        &mut splash,
                        &mut main_revealed,
                        &mut last_maximized,
                    );
                } else {
                    show_and_focus_window(&window);
                }
            }
            Event::LoopDestroyed => {
                discord_rpc.shutdown();
                if main_revealed {
                    capture_and_save_state(&window, &mut app_state);
                }
            }
            _ => {}
        }
    });
}

fn build_splash_screen(
    event_loop: &EventLoop<UserEvent>,
    web_context: &mut WebContext,
    proxy: &EventLoopProxy<UserEvent>,
) -> Option<SplashHandle> {
    let mut builder = WindowBuilder::new()
        .with_title("YouTube Music")
        .with_decorations(false)
        .with_resizable(false)
        .with_minimizable(false)
        .with_maximizable(false)
        .with_inner_size(LogicalSize::new(
            SPLASH_LOGICAL_WIDTH,
            SPLASH_LOGICAL_HEIGHT,
        ))
        .with_window_icon(icon::create_window_icon())
        .with_theme(Some(Theme::Dark))
        .with_visible(false);

    if let Some(monitor) = event_loop
        .primary_monitor()
        .or_else(|| event_loop.available_monitors().next())
    {
        let scale = monitor.scale_factor();
        let mon_pos = monitor.position();
        let mon_size = monitor.size();
        let phys_w = (SPLASH_LOGICAL_WIDTH * scale).round() as i32;
        let phys_h = (SPLASH_LOGICAL_HEIGHT * scale).round() as i32;
        let x = mon_pos.x + (mon_size.width as i32 - phys_w) / 2;
        let y = mon_pos.y + (mon_size.height as i32 - phys_h) / 2;
        builder = builder.with_position(PhysicalPosition::new(x, y));
    }

    #[cfg(windows)]
    {
        builder = builder
            .with_undecorated_shadow(true)
            .with_skip_taskbar(true);
    }
    #[cfg(target_os = "linux")]
    {
        builder = builder.with_skip_taskbar(true);
    }

    let splash_window = builder.build(event_loop).ok()?;

    #[cfg(windows)]
    {
        win32::configure_frameless_dwm(splash_window.hwnd());
    }

    let splash_proxy = proxy.clone();
    let wv_builder = WebViewBuilder::new_with_web_context(web_context)
        .with_html(SPLASH_HTML)
        .with_background_color((3, 3, 3, 255))
        .with_ipc_handler(move |req| {
            if let Some(cmd) = parse_splash_ipc_command(req.body()) {
                let _ = splash_proxy.send_event(UserEvent::SplashIpc(cmd));
            }
        });

    #[cfg(windows)]
    let wv_builder = wv_builder.with_theme(wry::Theme::Dark);

    #[cfg(target_os = "linux")]
    let splash_webview = wv_builder.build_gtk(splash_window.default_vbox()?).ok()?;
    #[cfg(not(target_os = "linux"))]
    let splash_webview = wv_builder.build(&splash_window).ok()?;
    splash_window.set_visible(true);
    splash_window.set_focus();

    Some(SplashHandle {
        webview: splash_webview,
        window: splash_window,
        anim_ready: false,
        finishing: false,
    })
}

fn spawn_splash_timers(proxy: EventLoopProxy<UserEvent>) {
    let _ = std::thread::Builder::new()
        .name("ytm-splash-timer".to_string())
        .spawn(move || {
            std::thread::sleep(SPLASH_GRACE_TIMEOUT);
            let _ = proxy.send_event(UserEvent::SplashGraceTimeout);
            std::thread::sleep(SPLASH_HARD_TIMEOUT.saturating_sub(SPLASH_GRACE_TIMEOUT));
            let _ = proxy.send_event(UserEvent::SplashHardTimeout);
        });
}

fn reveal_main_window(
    window: &Window,
    webview: &WebView,
    app_state: &AppState,
    ui_strings: UiStrings,
    splash: &mut Option<SplashHandle>,
    main_revealed: &mut bool,
    last_maximized: &mut bool,
) {
    if *main_revealed {
        return;
    }
    *main_revealed = true;

    // Restore maximized state AFTER window creation (never via WindowBuilder::with_maximized)
    // to avoid tao's undecorated-shadow startup offset/flash artifact.
    if app_state.maximized {
        window.set_maximized(true);
    }
    *last_maximized = window.is_maximized();
    window.set_visible(true);
    window.set_focus();
    #[cfg(windows)]
    win32::bring_to_foreground(window.hwnd());
    sync_js_window_state(window, webview, true, app_state.discord_rpc, ui_strings);

    // Hide and drop the splash window after the main window is visible so there
    // is zero desktop flash and clean foreground focus handoff.
    if let Some(handle) = splash.take() {
        handle.window.set_visible(false);
        drop(handle);
    }
}

fn handle_tray_action(
    action: TrayAction,
    window: &Window,
    webview: &WebView,
    app_state: &mut AppState,
    discord_rpc: &DiscordRpcHandle,
    control_flow: &mut ControlFlow,
) {
    match action {
        TrayAction::ToggleVisibility => {
            if window.is_visible() && !window.is_minimized() {
                capture_and_save_state(window, app_state);
                window.set_visible(false);
            } else {
                show_and_focus_window(window);
            }
        }
        TrayAction::ToggleCloseToTray(enabled) => {
            app_state.close_to_tray = enabled;
            app_state.save();
        }
        TrayAction::ToggleDiscordRpc(enabled) => {
            app_state.discord_rpc = enabled;
            app_state.save();
            discord_rpc.set_enabled(enabled);
            sync_js_rpc_enabled(webview, enabled);
        }
        TrayAction::Quit => {
            capture_and_save_state(window, app_state);
            *control_flow = ControlFlow::Exit;
        }
    }
}

fn handle_close_request(
    window: &Window,
    app_state: &mut AppState,
    tray_available: bool,
    control_flow: &mut ControlFlow,
) {
    capture_and_save_state(window, app_state);
    if app_state.close_to_tray && tray_available {
        window.set_visible(false);
    } else {
        *control_flow = ControlFlow::Exit;
    }
}

fn capture_and_save_state(window: &Window, app_state: &mut AppState) {
    let maximized = window.is_maximized();
    let minimized = window.is_minimized();
    app_state.maximized = maximized;

    if window.is_visible() && !maximized && !minimized {
        let size = window.inner_size();
        if size.width > 0 && size.height > 0 {
            app_state.width = size.width;
            app_state.height = size.height;
        }
        if let Ok(pos) = window.outer_position()
            && pos.x > -16000
            && pos.y > -16000
        {
            app_state.x = Some(pos.x);
            app_state.y = Some(pos.y);
        }
    }
    app_state.save();
}

fn show_and_focus_window(window: &Window) {
    if window.is_minimized() {
        window.set_minimized(false);
    }
    window.set_visible(true);
    window.set_focus();
    #[cfg(windows)]
    win32::bring_to_foreground(window.hwnd());
}

fn sync_js_window_state(
    window: &Window,
    webview: &WebView,
    focused: bool,
    rpc_enabled: bool,
    ui_strings: UiStrings,
) {
    sync_js_platform(webview);
    sync_js_maximized(webview, window.is_maximized());
    sync_js_focused(webview, focused);
    sync_js_rpc_enabled(webview, rpc_enabled);
    sync_js_locale(webview, ui_strings);
}

fn sync_js_rpc_enabled(webview: &WebView, enabled: bool) {
    let _ = webview.evaluate_script(&format!("window.__ytmSetRpcEnabled?.({enabled});"));
}

fn current_platform_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "windows"
    }
}

fn sync_js_platform(webview: &WebView) {
    let platform = current_platform_name();
    let _ = webview.evaluate_script(&format!("window.__ytmSetPlatform?.(\"{platform}\");"));
}

fn sync_js_locale(webview: &WebView, ui_strings: UiStrings) {
    let min_json = serde_json::to_string(ui_strings.btn_minimize).unwrap_or_default();
    let close_json = serde_json::to_string(ui_strings.btn_close).unwrap_or_default();
    let _ = webview.evaluate_script(&format!(
        "window.__ytmSetLocale?.({min_json}, {close_json});"
    ));
}

fn sync_js_maximized(webview: &WebView, maximized: bool) {
    let _ = webview.evaluate_script(&format!("window.__ytmSetMaximized?.({maximized});"));
}

fn sync_js_focused(webview: &WebView, focused: bool) {
    let _ = webview.evaluate_script(&format!("window.__ytmSetFocused?.({focused});"));
}

fn sanitize_window_title(raw: &str) -> String {
    const MAX_TITLE_CHARS: usize = 128;
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return "YouTube Music".to_string();
    }
    if trimmed.chars().count() <= MAX_TITLE_CHARS {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(MAX_TITLE_CHARS - 1).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::{INJECT_CHROME_JS, SPLASH_HTML, sanitize_window_title};

    #[test]
    fn sanitizes_window_title_controls_and_length() {
        assert_eq!(sanitize_window_title("   \n\t  "), "YouTube Music");
        assert_eq!(sanitize_window_title("Song\u{0000}\r\nTitle"), "SongTitle");
        let long = "a".repeat(200);
        let sanitized = sanitize_window_title(&long);
        assert_eq!(sanitized.chars().count(), 128);
        assert!(sanitized.ends_with('…'));
    }

    #[test]
    fn inject_script_avoids_trusted_types_html_sinks() {
        for forbidden in [
            "innerHTML",
            "outerHTML",
            "insertAdjacentHTML",
            "document.write",
        ] {
            assert!(
                !INJECT_CHROME_JS.contains(forbidden),
                "inject.js must not use `{forbidden}` (blocked by YouTube Music Trusted Types CSP)"
            );
        }
        assert!(INJECT_CHROME_JS.contains("createElementNS"));
        assert!(INJECT_CHROME_JS.contains("window.top !== window.self"));
    }

    #[test]
    fn splash_html_contains_required_animation_and_ipc_hooks() {
        assert!(SPLASH_HTML.contains(">Music<"));
        assert!(SPLASH_HTML.contains("splash_anim_ready"));
        assert!(SPLASH_HTML.contains("splash_complete"));
        assert!(SPLASH_HTML.contains("__ytmSplashFinish"));
        assert!(SPLASH_HTML.contains("word-mask"));
    }
}
