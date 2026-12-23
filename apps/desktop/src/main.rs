//! theONEBOT desktop: one native window (WKWebView, WebView2 or WebKitGTK via
//! wry) that starts the bundled `nexus-daemon`, then shows its dashboard at
//! `http://127.0.0.1:<port>`. No IPC is exposed to the page; the app
//! only owns the daemon's lifetime.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod daemon;
#[cfg(windows)]
mod scheme;

use std::sync::{Arc, Mutex};

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use wry::{NewWindowResponse, WebView, WebViewBuilder};

enum UserEvent {
    Ready { url: String },
    Failed(String),
}

type Slot = Arc<Mutex<daemon::Slot>>;

const SPLASH: &str = include_str!("splash.html");

fn main() {
    let home = match daemon::resolve_home() {
        Ok(h) => h,
        Err(e) => return fatal(&e),
    };
    if let Err(e) = daemon::seed_home(&home) {
        return fatal(&format!("{}: {e}", home.display()));
    }
    // A second launch (or a theonebot:// link on Windows/Linux) exits here, so
    // only one daemon ever runs per home. macOS routes links to the running app.
    let _lock = match daemon::InstanceLock::acquire(&home) {
        Ok(Some(l)) => l,
        Ok(None) => return,
        Err(e) => return fatal(&e),
    };
    #[cfg(windows)]
    scheme::register_theonebot_scheme();

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    #[cfg(target_os = "macos")]
    let _menu = macos_menu();

    let window = WindowBuilder::new()
        .with_title("theONEBOT")
        .with_inner_size(LogicalSize::new(1280.0, 840.0))
        .with_min_inner_size(LogicalSize::new(900.0, 600.0))
        .build(&event_loop)
        .expect("cannot create the window");

    let allowed_origin: Arc<Mutex<Option<String>>> = Arc::default();
    let webview = build_webview(
        &window,
        Arc::clone(&allowed_origin),
        #[cfg(windows)]
        &home,
    );

    let slot: Slot = Arc::default();
    {
        let slot = Arc::clone(&slot);
        let proxy = event_loop.create_proxy();
        let home = home.clone();
        let allowed_origin = Arc::clone(&allowed_origin);
        std::thread::spawn(move || start(&home, &slot, &allowed_origin, &proxy));
    }

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UserEvent::Ready { url }) => {
                if let Err(e) = webview.load_url(&url) {
                    show_error(&webview, &format!("cannot open the dashboard: {e}"));
                }
            }
            Event::UserEvent(UserEvent::Failed(msg)) => show_error(&webview, &msg),
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *control_flow = ControlFlow::Exit,
            #[cfg(target_os = "macos")]
            Event::Opened { .. } | Event::Reopen { .. } => {
                window.set_visible(true);
                window.set_minimized(false);
                window.set_focus();
            }
            Event::LoopDestroyed => daemon::shutdown(&slot),
            _ => {}
        }
    });
}

fn build_webview(
    window: &Window,
    allowed_origin: Arc<Mutex<Option<String>>>,
    #[cfg(windows)] home: &std::path::Path,
) -> WebView {
    #[cfg(not(windows))]
    let builder = WebViewBuilder::new();
    // WebView2 defaults to a folder next to the executable, which is read-only
    // under Program Files. The context must outlive the webview, and there is
    // one per process, so it is leaked.
    #[cfg(windows)]
    let builder = WebViewBuilder::new_with_web_context(Box::leak(Box::new(
        wry::WebContext::new(Some(home.join("webview"))),
    )));
    let builder = builder
        .with_html(SPLASH)
        // The window only ever shows the splash and the daemon's own origin;
        // any other link opens in the user's browser.
        .with_navigation_handler(move |url| {
            let origin = allowed_origin.lock().ok().and_then(|g| g.clone());
            let inside = url.starts_with("about:")
                || url.starts_with("data:")
                || origin.is_some_and(|o| url == o || url.starts_with(&format!("{o}/")));
            if !inside {
                open_external(&url);
            }
            inside
        })
        .with_new_window_req_handler(|url, _features| {
            open_external(&url);
            NewWindowResponse::Deny
        });

    #[cfg(not(target_os = "linux"))]
    let webview = builder.build(window);
    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("gtk vbox"))
    };
    #[cfg(windows)]
    if let Err(e) = &webview {
        fatal(&format!(
            "cannot create the system webview: {e}\n\nInstall the Microsoft Edge WebView2 \
             Runtime, then open theONEBOT again."
        ));
    }
    webview.expect("cannot create the system webview")
}

fn start(
    home: &std::path::Path,
    slot: &Slot,
    allowed_origin: &Mutex<Option<String>>,
    proxy: &EventLoopProxy<UserEvent>,
) {
    let result = (|| -> Result<String, String> {
        let addr = daemon::bind_addr(home)?;
        if daemon::port_in_use(addr) {
            return Err(format!(
                "Port {} is already in use. Another theONEBOT daemon may be running: stop it, \
                 or change bind_addr in {}",
                addr.port(),
                home.join("config").join("policies.toml").display()
            ));
        }
        let bin = daemon::sidecar_path()?;
        let path = daemon::daemon_path();
        let pid = daemon::spawn_into(slot, &bin, home, path.as_deref())?;
        eprintln!("theonebot: daemon pid {pid} on {addr}, home {}", home.display());
        let log = home.join("runtime").join("logs").join("desktop-daemon.log");
        daemon::wait_ready(slot, home, addr).map_err(|e| format!("{e}. Log: {}", log.display()))?;
        let token = daemon::read_token(home)?;
        let origin = daemon::dashboard_origin(addr);
        *allowed_origin.lock().map_err(|_| "origin lock poisoned".to_owned())? =
            Some(origin.clone());
        Ok(daemon::dashboard_url(&origin, &token))
    })();
    let _ = proxy.send_event(match result {
        Ok(url) => UserEvent::Ready { url },
        Err(e) => UserEvent::Failed(e),
    });
}

fn show_error(webview: &WebView, msg: &str) {
    eprintln!("theonebot: {msg}");
    // A JSON string literal is a valid, escaped JS string literal.
    let arg = serde_json::Value::String(msg.to_owned()).to_string();
    let _ = webview.evaluate_script(&format!("window.theonebotError && window.theonebotError({arg})"));
}

/// Opens an http(s) link in the default browser. Other schemes are dropped.
fn open_external(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    #[cfg(target_os = "macos")]
    let mut cmd = std::process::Command::new("/usr/bin/open");
    #[cfg(target_os = "linux")]
    let mut cmd = std::process::Command::new("xdg-open");
    #[cfg(windows)]
    let mut cmd = {
        let mut c = std::process::Command::new("rundll32.exe");
        c.arg("url.dll,FileProtocolHandler");
        c
    };
    // Reap the launcher so repeated links leave no zombie processes.
    if let Ok(mut child) = cmd.arg(url).spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// Errors before the window exists go to stderr; there is nothing else to show.
/// A Windows GUI app has no stderr, so there they go to a message box.
fn fatal(msg: &str) {
    eprintln!("theonebot: {msg}");
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (text, title) = (wide(msg), wide("theONEBOT"));
        // SAFETY: both strings are NUL-terminated and outlive the call.
        unsafe {
            MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
        }
    }
    std::process::exit(1);
}

/// AppKit gives keyboard shortcuts (Cmd+Q, Cmd+C/V in the webview) only
/// through the menu bar, so a minimal standard one is required.
#[cfg(target_os = "macos")]
fn macos_menu() -> muda::Menu {
    use muda::{Menu, PredefinedMenuItem as P, Submenu};
    let menu = Menu::new();
    let app = Submenu::new("theONEBOT", true);
    let edit = Submenu::new("Edit", true);
    let win = Submenu::new("Window", true);
    let _ = app.append_items(&[
        &P::about(None, None),
        &P::separator(),
        &P::hide(None),
        &P::hide_others(None),
        &P::show_all(None),
        &P::separator(),
        &P::quit(None),
    ]);
    let _ = edit.append_items(&[
        &P::undo(None),
        &P::redo(None),
        &P::separator(),
        &P::cut(None),
        &P::copy(None),
        &P::paste(None),
        &P::select_all(None),
    ]);
    let _ = win.append_items(&[&P::minimize(None), &P::fullscreen(None), &P::close_window(None)]);
    let _ = menu.append_items(&[&app, &edit, &win]);
    menu.init_for_nsapp();
    win.set_as_windows_menu_for_nsapp();
    menu
}
