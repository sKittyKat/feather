//! Feather Setup. As FeatherSetup.exe (with Feather packed inside) it installs Feather for the
//! current user; copied into the install folder as uninstall.exe it removes it again.
//!
//! `--silent` installs or uninstalls without a window (`--desktop` adds the desktop shortcut,
//! `--delete-data` also removes your browsing data). `--pack <setup> <feather.exe> <out>` builds
//! FeatherSetup.exe (see make-installer.ps1).

// A normal Windows app in every build: no console window.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod system;

use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};
use system::{Paths, Payload};
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows, WindowExtWindows};
use tao::window::{Icon, Window, WindowBuilder};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::HSTRING;
use wry::http::Request;
use wry::{NewWindowResponse, WebContext, WebViewBuilder, WebViewBuilderExtWindows};

const PAGE: &str = include_str!("ui.html");
const WIDTH: f64 = 460.0;
const HEIGHT: f64 = 524.0;

enum Ev {
    Ui(String),
    Step(String),
    /// The work is over: `Ok(true)` when the uninstaller must delete itself once it quits.
    Finished(Result<bool, String>),
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);

    if args.first().map(String::as_str) == Some("--pack") {
        let r = match (args.get(1), args.get(2), args.get(3)) {
            (Some(setup), Some(app), Some(out)) => Payload::pack(Path::new(setup), Path::new(app), Path::new(out)),
            _ => Err("usage: feather-setup --pack <feather-setup.exe> <feather.exe> <FeatherSetup.exe>".into()),
        };
        if let Err(e) = &r {
            message(e, MB_ICONERROR);
        }
        std::process::exit(if r.is_ok() { 0 } else { 1 });
    }

    let silent = has("--silent");
    let paths = match system::paths() {
        Ok(p) => p,
        Err(e) => {
            if !silent {
                message(&e, MB_ICONERROR);
            }
            std::process::exit(1);
        }
    };

    if has("--uninstall") {
        let webview_missing = wry::webview_version().is_err();
        if silent || webview_missing {
            if webview_missing && !silent && !ask("Uninstall Feather?\n\nYour bookmarks, history and settings are kept.") {
                return;
            }
            let r = system::uninstall(&paths, silent && has("--delete-data"), &|_| {});
            if let Ok(true) = r {
                system::delete_self_later(&paths);
            }
            if let (Err(e), false) = (&r, silent) {
                message(e, MB_ICONERROR);
            }
            std::process::exit(if r.is_ok() { 0 } else { 1 });
        }
        return run_ui(paths, None);
    }

    let payload = match Payload::read_self() {
        Ok(p) => p,
        Err(e) => {
            if !silent {
                message(&e, MB_ICONERROR);
            }
            std::process::exit(2);
        }
    };
    if silent {
        let r = system::install(&paths, &payload, has("--desktop"), &|_| {});
        std::process::exit(if r.is_ok() { 0 } else { 1 });
    }
    if wry::webview_version().is_err() {
        if ask("Feather needs the Microsoft Edge WebView2 Runtime, which is missing on this PC.\n\nOpen Microsoft's download page for it?") {
            system::shell_open("https://developer.microsoft.com/microsoft-edge/webview2/");
        }
        return;
    }
    run_ui(paths, Some(payload));
}

fn message(text: &str, icon: MESSAGEBOX_STYLE) {
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Feather Setup"), MB_OK | icon) };
}

fn ask(text: &str) -> bool {
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Feather Setup"), MB_YESNO | MB_ICONQUESTION) == IDYES }
}

/// What the page needs to know to draw itself.
fn page_state(paths: &Paths, payload: Option<&Payload>) -> Value {
    let parts: Vec<String> = paths.dir.components().rev().take(4).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let short: Vec<&str> = parts.iter().rev().map(String::as_str).collect();
    let size_mb = payload.map(|p| (p.app.len() + p.stub.len()) as f64 / 1_048_576.0).unwrap_or(0.0);
    json!({
        "mode": if payload.is_some() { "install" } else { "uninstall" },
        "version": system::VERSION,
        "installed": system::installed_version(paths),
        "running": system::feather_running(paths),
        "location": paths.dir.to_string_lossy(),
        "shortLocation": short,
        "desktopShortcut": paths.desktop.is_file(),
        "sizeMb": (size_mb * 10.0).round() / 10.0,
    })
}

fn run_ui(paths: Paths, payload: Option<Payload>) {
    let install = payload.is_some();
    // The state goes into a <script>: "</" is escaped so no value can end the script early.
    let state = page_state(&paths, payload.as_ref()).to_string().replace("</", "<\\/");
    let html = PAGE.replace("/*STATE*/{}", &state);

    let event_loop = EventLoopBuilder::<Ev>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title(if install { "Feather Setup" } else { "Uninstall Feather" })
        .with_inner_size(LogicalSize::new(WIDTH, HEIGHT))
        .with_resizable(false)
        .with_maximizable(false)
        // No Windows title bar: the page draws its own window buttons, like Feather itself.
        .with_decorations(false)
        .with_undecorated_shadow(true)
        // Shown once the page has drawn, so it never flashes white.
        .with_visible(false)
        .with_window_icon(Icon::from_resource(1, None).ok())
        .with_taskbar_icon(Icon::from_resource(1, None).ok())
        .build(&event_loop)
        .expect("could not create the window");
    center(&window);
    unsafe {
        let pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(HWND(window.hwnd() as _), DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as _, size_of_val(&pref) as u32);
    }

    // The page's engine data is throwaway: private mode, in a temp folder (never next to the setup file).
    let mut ctx = WebContext::new(Some(std::env::temp_dir().join("Feather Setup")));
    let p = proxy.clone();
    let webview = WebViewBuilder::new_with_web_context(&mut ctx)
        .with_html(html)
        .with_incognito(true)
        .with_devtools(false)
        .with_default_context_menus(false)
        .with_browser_accelerator_keys(false)
        .with_hotkeys_zoom(false)
        // The page never goes anywhere else, and never opens windows.
        .with_navigation_handler(|url| url.starts_with("about:") || url.starts_with("data:"))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_ipc_handler(move |req: Request<String>| {
            let _ = p.send_event(Ev::Ui(req.into_body()));
        })
        .build(&window)
        .expect("could not create the setup page");

    let paths = Arc::new(paths);
    let payload = payload.map(Arc::new);
    let mut busy = false;
    let mut delete_self = false;

    event_loop.run(move |event, _, cf| {
        *cf = ControlFlow::Wait;
        let quit = |cf: &mut ControlFlow, delete_self: bool| {
            if delete_self {
                system::delete_self_later(&paths);
            }
            *cf = ControlFlow::Exit;
        };
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } if !busy => quit(cf, delete_self),
            // Grey window buttons while another app is in front, like macOS.
            Event::WindowEvent { event: WindowEvent::Focused(_), .. } => {
                let active = unsafe { GetForegroundWindow().0 as isize == window.hwnd() };
                let _ = webview.evaluate_script(&format!("setup.active({active})"));
            }
            Event::UserEvent(Ev::Step(text)) => {
                let _ = webview.evaluate_script(&format!("setup.step({})", json!(text)));
            }
            Event::UserEvent(Ev::Finished(r)) => {
                busy = false;
                let script = match r {
                    Ok(later) => {
                        delete_self = later;
                        "setup.done()".to_string()
                    }
                    Err(e) => format!("setup.failed({})", json!(e)),
                };
                let _ = webview.evaluate_script(&script);
            }
            Event::UserEvent(Ev::Ui(msg)) => {
                let v: Value = serde_json::from_str(&msg).unwrap_or_default();
                match v["cmd"].as_str().unwrap_or_default() {
                    "ready" => {
                        window.set_visible(true);
                        window.set_focus();
                        let _ = webview.focus();
                    }
                    "drag" => {
                        let _ = window.drag_window();
                    }
                    "minimize" => window.set_minimized(true),
                    "close" if !busy => quit(cf, delete_self),
                    "install" if !busy => {
                        let Some(payload) = payload.clone() else { return };
                        busy = true;
                        let desktop = v["desktop"].as_bool().unwrap_or(true);
                        let (paths, p) = (paths.clone(), proxy.clone());
                        std::thread::spawn(move || {
                            let step = |s: &str| {
                                let _ = p.send_event(Ev::Step(s.to_string()));
                            };
                            let r = system::install(&paths, &payload, desktop, &step).map(|_| false);
                            let _ = p.send_event(Ev::Finished(r));
                        });
                    }
                    "uninstall" if !busy && payload.is_none() => {
                        busy = true;
                        let delete_data = v["deleteData"].as_bool().unwrap_or(false);
                        let (paths, p) = (paths.clone(), proxy.clone());
                        std::thread::spawn(move || {
                            let step = |s: &str| {
                                let _ = p.send_event(Ev::Step(s.to_string()));
                            };
                            let r = system::uninstall(&paths, delete_data, &step);
                            let _ = p.send_event(Ev::Finished(r));
                        });
                    }
                    "open" if !busy => match system::launch(&paths) {
                        Ok(()) => quit(cf, false),
                        Err(e) => {
                            let _ = webview.evaluate_script(&format!("setup.failed({})", json!(e)));
                        }
                    },
                    "defaults" => system::open_default_apps(),
                    _ => {}
                }
            }
            _ => {}
        }
    });
}

/// Puts the window in the middle of the screen, a little above center like a dialog.
fn center(window: &Window) {
    if let Some(m) = window.current_monitor().or_else(|| window.primary_monitor()) {
        let (pos, size, win) = (m.position(), m.size(), window.outer_size());
        let x = pos.x + (size.width as i32 - win.width as i32) / 2;
        let y = pos.y + (size.height as i32 - win.height as i32) * 2 / 5;
        window.set_outer_position(PhysicalPosition::new(x, y));
    }
}
