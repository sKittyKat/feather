//! Direct WebView2 (Chromium) controls that wry does not expose: security settings, tracking
//! prevention, our own navigation and pop-up policy, keyboard shortcuts, sleeping tabs and
//! memory measurement / trimming.

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::ProcessStatus::{K32EmptyWorkingSet, K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_VM_READ};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR};
use wry::{WebView, WebViewExtWindows};

/// Chromium switches for every webview (they share one engine, so they must all match).
/// Memory: no spare pre-started renderer, no back/forward page cache, one process per site.
/// V8 keeps its normal heap sizing on purpose: `--optimize-for-size` shrinks the young generation
/// to 1 MB, so script-heavy sites (YouTube, web apps) garbage-collect constantly and stutter.
/// Memory is saved where it costs no smoothness instead: hidden tabs drop to a low memory target,
/// then sleep, then unload. Privacy: no hyperlink-auditing pings. Edge's out-of-process mini menus
/// stay off as in wry's defaults. SmartScreen is deliberately left ON (wry turns it off).
/// Background timers: Chromium's intensive throttling (a hidden page's timers run only once a
/// minute) is off. Measured in WebView2, it set in about a minute after a tab was hidden and
/// stretched a chat page's 10-second heartbeat to 60 seconds, long enough for a server to drop
/// the connection. Feather freezes idle background tabs outright, so the only hidden pages still
/// running are the ones holding a live connection or playing, which need their timers on time.
/// They keep Chromium's ordinary background limit (about one wake-up a second).
pub const ENGINE_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,SpareRendererForSitePerProcess,BackForwardCache,Translate,MediaRouter,OptimizationHints,IntensiveWakeUpThrottling --process-per-site --no-pings";

/// Whether Feather's window (or a window it owns, such as the find bar) is the one in front.
/// tao's own "focused" turns false as soon as a page or the toolbar takes the keyboard focus,
/// so it can't tell whether the window is active.
pub fn is_foreground(hwnd: isize) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        fg.0 as isize == hwnd || GetAncestor(fg, GA_ROOTOWNER).0 as isize == hwnd
    }
}

static ON_FOREGROUND: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

/// Calls `f` whenever any window comes to the front (Windows tells the UI thread's message loop).
pub fn on_foreground_change(f: impl Fn() + Send + Sync + 'static) {
    unsafe extern "system" fn changed(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
        if let Some(f) = ON_FOREGROUND.get() {
            f();
        }
    }
    if ON_FOREGROUND.set(Box::new(f)).is_ok() {
        unsafe {
            SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(changed), 0, 0, WINEVENT_OUTOFCONTEXT);
        }
    }
}

/// Runs in every page and frame at document start; acts only on YouTube (see the file).
pub const SMOOTH_VIDEO_JS: &str = include_str!("smooth_video.js");

/// Runs in every page's top frame at document start: it notes the page's live connections, so a
/// background tab holding a chat or call isn't put to sleep (see the file).
pub fn live_connections_js() -> String {
    include_str!("live_connections.js").replace("__FEATHER_LIVE__", live_key())
}

/// The name of the page function Feather asks, and the mark on what its page script reports;
/// random for each run of Feather.
pub fn live_key() -> &'static str {
    use std::hash::BuildHasher;
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEY.get_or_init(|| format!("__feather{:016x}", std::collections::hash_map::RandomState::new().hash_one(std::process::id())))
}

/// Asks a tab whether its page holds a live connection (a WebSocket, a server-sent event stream or
/// a WebRTC call). Anything but a plain `true` (no script, an error, a page that went away) is no.
pub fn ask_live(wv: &WebView, answer: impl Fn(bool) + Send + 'static) {
    let js = format!("(()=>{{try{{return window.{}()===true}}catch(e){{return false}}}})()", live_key());
    // If the script can't be sent, no answer comes and the memory saver asks again later.
    let _ = wv.evaluate_script_with_callback(&js, move |r| answer(r.trim() == "true"));
}

pub struct NavRequest {
    pub url: String,
    pub nav_id: u64,
    pub history_nav: bool,
    pub redirected: bool,
    pub user_initiated: bool,
}

pub struct PopupRequest {
    /// Hand this to `finish_popup` with the new tab's webview (or None to refuse).
    pub id: u64,
    pub url: String,
    pub user_initiated: bool,
    pub background: bool,
    /// A script window (`window.open` with a size, position or name), as sign-in pop-ups are,
    /// rather than a link opening in a new tab.
    pub script_window: bool,
}

thread_local! {
    /// Pop-ups waiting for their tab: the engine's request, held open until Feather has built
    /// the tab that becomes the new window.
    static POPUPS: std::cell::RefCell<std::collections::HashMap<u64, (ICoreWebView2NewWindowRequestedEventArgs, ICoreWebView2Deferral)>> =
        Default::default();
    static NEXT_POPUP: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

/// Answers a pop-up request (see `TabHooks::on_popup`). With a webview, that new tab becomes the
/// pop-up: `window.open` gets it back, and it can talk to the page that opened it and close
/// itself, as sign-in windows ("Sign in with Google") do. Without one, the page gets nothing, as
/// with a blocked pop-up. The webview must be new and not yet navigated.
pub fn finish_popup(id: u64, new: Option<&WebView>) {
    let Some((args, deferral)) = POPUPS.with(|p| p.borrow_mut().remove(&id)) else { return };
    unsafe {
        if let Some(wv) = new {
            if let Err(e) = args.SetNewWindow(&wv.webview()) {
                eprintln!("[popup] could not hand over the new tab: {e}");
            }
        }
        let _ = deferral.Complete();
    }
}


/// Makes a webview a window that opens any address without contacting it: every page in it is
/// empty, runs no scripts, makes no sound and downloads nothing (see App::decoy). Refusing its
/// navigations wouldn't do: the engine asks the server first.
pub fn keep_empty(wv: &WebView, env: &ICoreWebView2Environment) {
    let core = wv.webview();
    let env = env.clone();
    let mut token = 0i64;
    unsafe {
        if let Ok(s) = core.Settings() {
            let _ = s.SetIsScriptEnabled(false);
        }
        if let Ok(w8) = core.cast::<ICoreWebView2_8>() {
            let _ = w8.SetIsMuted(true);
        }
        if let Ok(w22) = core.cast::<ICoreWebView2_22>() {
            let _ = w22.AddWebResourceRequestedFilterWithRequestSourceKinds(&HSTRING::from("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL);
        }
        let _ = core.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let page = windows::Win32::UI::Shell::SHCreateMemStream(Some(b"<!doctype html><title></title>"));
                args.SetResponse(&env.CreateWebResourceResponse(page.as_ref(), 200, &HSTRING::from("OK"), &HSTRING::from("Content-Type: text/html\r\nCache-Control: no-store"))?)
            })),
            &mut token,
        );
        // Web pages only: nothing that starts an app or opens a file.
        let _ = core.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                let url = pwstr_string(|p| args.Uri(p));
                if !matches!(crate::nav::scheme_of(&url).as_str(), "http" | "https" | "about") { args.SetCancel(true) } else { Ok(()) }
            })),
            &mut token,
        );
        if let Ok(w4) = core.cast::<ICoreWebView2_4>() {
            let _ = w4.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(|_, args| match args {
                    Some(args) => args.SetCancel(true),
                    None => Ok(()),
                })),
                &mut token,
            );
        }
    }
}

pub struct DownloadRequest {
    pub url: String,
    /// Where the engine would save it; its file name comes from the website.
    pub suggested: std::path::PathBuf,
}

/// A running download, and the file Feather chose for it.
struct Tracked {
    op: ICoreWebView2DownloadOperation,
    path: std::path::PathBuf,
    /// Earlier tries of it (see `starting_over`), kept until it ends: once they are let go, the
    /// engine never says how the download ended.
    earlier: Vec<ICoreWebView2DownloadOperation>,
}

thread_local! {
    /// The engine's running downloads, by Feather's id.
    static DOWNLOADS: std::cell::RefCell<std::collections::HashMap<u64, Tracked>> = Default::default();
}

fn download_op(id: u64) -> Option<ICoreWebView2DownloadOperation> {
    DOWNLOADS.with(|d| d.borrow().get(&id).map(|t| t.op.clone()))
}

/// A download the server broke off, which the engine is starting again from the beginning (it
/// tries up to five times). The engine asks where to save each new try, as a new download, and
/// stops reporting on the old one: still running, nothing saved, the break as its reason.
fn starting_over(op: &ICoreWebView2DownloadOperation) -> bool {
    let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
    let mut why = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
    unsafe {
        op.State(&mut state).is_ok()
            && state == COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS
            && op.InterruptReason(&mut why).is_ok()
            && why != COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NONE
            && bytes_received(op) == 0
    }
}

fn bytes_received(op: &ICoreWebView2DownloadOperation) -> u64 {
    let mut n = 0i64;
    unsafe {
        let _ = op.BytesReceived(&mut n);
    }
    n.max(0) as u64
}

pub enum DownloadNow {
    /// Bytes saved so far, and the file's size if the server said it.
    Running(u64, Option<u64>),
    /// It ended; `on_download_end` has been or is being told.
    Ended,
    /// The engine doesn't know it (any more), and won't say how it ended.
    Gone,
}

/// How far a download is.
pub fn download_now(id: u64) -> DownloadNow {
    let Some(op) = download_op(id) else { return DownloadNow::Gone };
    let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
    let mut total = -1i64;
    unsafe {
        if op.State(&mut state).is_err() {
            return DownloadNow::Gone;
        }
        let _ = op.TotalBytesToReceive(&mut total);
    }
    if state == COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS {
        DownloadNow::Running(bytes_received(&op), u64::try_from(total).ok().filter(|t| *t > 0))
    } else {
        DownloadNow::Ended
    }
}

/// Stops a running download; the engine deletes what it had saved. `on_download_end` follows.
pub fn cancel_download(id: u64) {
    if let Some(op) = download_op(id) {
        unsafe {
            let _ = op.Cancel();
        }
    }
}

/// Lets go of a download once Feather has noted how it ended.
pub fn forget_download(id: u64) {
    let op = DOWNLOADS.with(|d| d.borrow_mut().remove(&id));
    drop(op);
}

/// Callbacks for one tab. They run on the UI thread inside engine events, so they must only
/// decide quickly and post events; they must never touch webviews directly.
pub struct TabHooks {
    pub on_navigate: Box<dyn FnMut(NavRequest) -> bool>,
    /// A navigation inside a frame: return false to stop it.
    pub on_frame_navigate: Box<dyn FnMut(String) -> bool>,
    /// The address of the page shown changed (new page, or a same-page history change).
    pub on_source: Box<dyn FnMut(String)>,
    /// A page asks for a new window (a pop-up, or a link that opens in a new tab). Return true to
    /// open it: then call `finish_popup` with the request's id once its tab is built.
    pub on_popup: Box<dyn FnMut(PopupRequest) -> bool>,
    /// The page asked to close its tab (`window.close()` in a window opened by a script).
    pub on_close: Box<dyn FnMut()>,
    /// A download wants to start: return Feather's id for it and the file to save it to, or None
    /// to refuse it.
    pub on_download: Box<dyn FnMut(DownloadRequest) -> Option<(u64, std::path::PathBuf)>>,
    /// A download ended: its id, "done", "failed" or "cancelled", and the bytes saved.
    pub on_download_end: Box<dyn Fn(u64, &'static str, u64)>,
    /// Called when a navigation finishes, with its id: None on success, else the error status.
    pub on_nav_done: Box<dyn FnMut(u64, Option<i32>)>,
    pub on_shortcut: Box<dyn FnMut(&'static str) -> bool>,
    pub on_fullscreen: Box<dyn FnMut(bool)>,
    pub on_audio: Box<dyn FnMut(bool)>,
}

unsafe fn pwstr_string(f: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut p = PWSTR::null();
    if f(&mut p).is_ok() { take_pwstr(p) } else { String::new() }
}

fn bool_of(f: impl FnOnce(*mut BOOL) -> windows::core::Result<()>) -> bool {
    let mut b = BOOL::default();
    f(&mut b).is_ok() && b.as_bool()
}

/// Locks down a webview's settings. Used for tabs and the toolbar.
pub fn harden(wv: &WebView, smartscreen: bool, tracking: &str) {
    let core = wv.webview();
    unsafe {
        if let Ok(s) = core.Settings() {
            let _ = s.SetAreHostObjectsAllowed(false);
            let _ = s.SetIsStatusBarEnabled(true); // show where links go before you click
            if let Ok(s4) = s.cast::<ICoreWebView2Settings4>() {
                let _ = s4.SetIsPasswordAutosaveEnabled(false);
            }
            if let Ok(s8) = s.cast::<ICoreWebView2Settings8>() {
                let _ = s8.SetIsReputationCheckingRequired(smartscreen);
            }
        }
    }
    set_tracking_prevention(wv, tracking);
}

/// What the ad blocker looks at: pages, frames, scripts, pictures and data. Style sheets, fonts
/// and media files go past Feather untouched.
const AD_CARRIERS: [COREWEBVIEW2_WEB_RESOURCE_CONTEXT; 6] = [
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING,
];

/// Turns the ad blocker's look at a tab's requests on or off (see `answer_ads`).
pub fn watch_requests(wv: &WebView, on: bool) {
    let Ok(core) = wv.webview().cast::<ICoreWebView2_22>() else { return };
    let any = HSTRING::from("*");
    for kind in AD_CARRIERS {
        unsafe {
            let _ = if on {
                core.AddWebResourceRequestedFilterWithRequestSourceKinds(&any, kind, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL)
            } else {
                core.RemoveWebResourceRequestedFilterWithRequestSourceKinds(&any, kind, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL)
            };
        }
    }
}

/// Answers a tab's requests to ad networks with Feather's own stand-ins (see ads::answer), so they
/// never leave the computer and look to the page like an ad network with no ad to show. `is_ad`
/// decides, from the address and whether it is a page or frame.
pub fn answer_ads(wv: &WebView, env: &ICoreWebView2Environment, is_ad: impl Fn(&str, bool) -> bool + 'static) {
    use crate::ads::{self, Kind};
    use windows::Win32::UI::Shell::SHCreateMemStream;
    let env = env.clone();
    let mut token = 0i64;
    unsafe {
        let _ = wv.webview().add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |view, args| {
                let Some(args) = args else { return Ok(()) };
                let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                args.ResourceContext(&mut context)?;
                let kind = match context {
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => Kind::Document,
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => Kind::Script,
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => Kind::Image,
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => Kind::Data,
                    _ => return Ok(()),
                };
                let request = args.Request()?;
                let url = pwstr_string(|p| request.Uri(p));
                if !is_ad(&url, kind == Kind::Document) {
                    return Ok(());
                }
                let (mime, body) = ads::answer(&url, kind);
                // The page that asked may read the answer, as ad networks allow.
                let sent = request.Headers()?;
                let header = |name: &str| pwstr_string(|p| sent.GetHeader(&HSTRING::from(name), p));
                let origin = header("Origin");
                let mut head = format!("Content-Type: {mime}\r\nCache-Control: private, no-store\r\nCross-Origin-Resource-Policy: cross-origin\r\nTiming-Allow-Origin: *");
                if origin.is_empty() || origin.contains(['\r', '\n']) {
                    head.push_str("\r\nAccess-Control-Allow-Origin: *");
                } else {
                    let wanted = header("Access-Control-Request-Headers");
                    head.push_str(&format!("\r\nAccess-Control-Allow-Origin: {origin}\r\nAccess-Control-Allow-Credentials: true\r\nVary: Origin"));
                    if !wanted.is_empty() && !wanted.contains(['\r', '\n']) {
                        head.push_str(&format!("\r\nAccess-Control-Allow-Headers: {wanted}\r\nAccess-Control-Allow-Methods: GET, HEAD, POST, PUT, OPTIONS"));
                    }
                }
                let stream = SHCreateMemStream(Some(body));
                args.SetResponse(&env.CreateWebResourceResponse(stream.as_ref(), 200, &HSTRING::from("OK"), &HSTRING::from(head))?)?;
                // An ad's empty frame would leave a hole in the page.
                if let (Kind::Document, Some(view)) = (kind, view) {
                    let js = format!("for(const f of document.querySelectorAll('iframe'))if(f.src==={})f.style.setProperty('display','none','important')", serde_json::json!(url));
                    let _ = view.ExecuteScript(&HSTRING::from(js), None);
                }
                Ok(())
            })),
            &mut token,
        );
    }
}

/// Puts a script into every page and frame the tab loads from now on, before the page's own, in
/// place of the script `old`. Returns the engine's name for it.
pub fn swap_page_script(wv: &WebView, old: Option<String>, js: Option<String>) -> Option<String> {
    let core = wv.webview();
    if let Some(old) = old {
        unsafe {
            let _ = core.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(old));
        }
    }
    let js = HSTRING::from(js?);
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = AddScriptToExecuteOnDocumentCreatedCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe { core.AddScriptToExecuteOnDocumentCreated(&js, &handler).map_err(Into::into) }),
        Box::new(move |result, id| {
            let _ = tx.send(id);
            result
        }),
    );
    rx.try_recv().ok()
}

/// Passes on what Feather's page script says from inside frames. (The top page's messages come
/// through wry.)
pub fn hear_frames(wv: &WebView, hear: impl Fn(String) + 'static) {
    fn listen(frame: &ICoreWebView2Frame, hear: std::rc::Rc<dyn Fn(String)>) {
        let mut token = 0i64;
        unsafe {
            if let Ok(f) = frame.cast::<ICoreWebView2Frame2>() {
                let hear = hear.clone();
                let _ = f.add_WebMessageReceived(
                    &FrameWebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            hear(pwstr_string(|p| args.TryGetWebMessageAsString(p)));
                        }
                        Ok(())
                    })),
                    &mut token,
                );
            }
            // Frames inside frames.
            if let Ok(f) = frame.cast::<ICoreWebView2Frame7>() {
                let _ = f.add_FrameCreated(
                    &FrameChildFrameCreatedEventHandler::create(Box::new(move |_, args| {
                        if let Some(frame) = args.and_then(|a| a.Frame().ok()) {
                            listen(&frame, hear.clone());
                        }
                        Ok(())
                    })),
                    &mut token,
                );
            }
        }
    }
    let Ok(core) = wv.webview().cast::<ICoreWebView2_4>() else { return };
    let hear: std::rc::Rc<dyn Fn(String)> = std::rc::Rc::new(hear);
    let mut token = 0i64;
    unsafe {
        let _ = core.add_FrameCreated(
            &FrameCreatedEventHandler::create(Box::new(move |_, args| {
                if let Some(frame) = args.and_then(|a| a.Frame().ok()) {
                    listen(&frame, hear.clone());
                }
                Ok(())
            })),
            &mut token,
        );
    }
}

pub fn set_smartscreen(wv: &WebView, on: bool) {
    unsafe {
        if let Ok(s8) = wv.webview().Settings().and_then(|s| s.cast::<ICoreWebView2Settings8>()) {
            let _ = s8.SetIsReputationCheckingRequired(on);
        }
    }
}

pub fn set_tracking_prevention(wv: &WebView, level: &str) {
    let level = match level {
        "off" => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_NONE,
        "basic" => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BASIC,
        "balanced" => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED,
        _ => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT,
    };
    unsafe {
        if let Ok(p3) = wv
            .webview()
            .cast::<ICoreWebView2_13>()
            .and_then(|w| w.Profile())
            .and_then(|p| p.cast::<ICoreWebView2Profile3>())
        {
            let _ = p3.SetPreferredTrackingPreventionLevel(level);
        }
    }
}

/// The toolbar may only ever show Feather's own UI page.
pub fn lock_ui_navigation(wv: &WebView) {
    let core = wv.webview();
    let mut token = 0i64;
    unsafe {
        let _ = core.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let url = pwstr_string(|p| args.Uri(p));
                    if !url.starts_with(crate::nav::UI) {
                        args.SetCancel(true)?;
                    }
                }
                Ok(())
            })),
            &mut token,
        );
    }
}

pub fn attach_tab_hooks(wv: &WebView, hooks: TabHooks) {
    let core = wv.webview();
    let controller = wv.controller();
    let TabHooks {
        mut on_navigate,
        mut on_frame_navigate,
        mut on_source,
        mut on_popup,
        mut on_close,
        mut on_download,
        on_download_end,
        mut on_nav_done,
        mut on_shortcut,
        mut on_fullscreen,
        mut on_audio,
    } = hooks;
    let mut token = 0i64;
    unsafe {
        // Every top-level navigation goes through Feather's policy (see nav::decide).
        let _ = core.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let url = pwstr_string(|p| args.Uri(p));
                let history_nav = args
                    .cast::<ICoreWebView2NavigationStartingEventArgs3>()
                    .map(|a3| {
                        let mut kind = COREWEBVIEW2_NAVIGATION_KIND::default();
                        let _ = a3.NavigationKind(&mut kind);
                        kind == COREWEBVIEW2_NAVIGATION_KIND_BACK_OR_FORWARD || kind == COREWEBVIEW2_NAVIGATION_KIND_RELOAD
                    })
                    .unwrap_or(false);
                let mut nav_id = 0u64;
                let _ = args.NavigationId(&mut nav_id);
                let redirected = bool_of(|b| args.IsRedirected(b));
                let user_initiated = bool_of(|b| args.IsUserInitiated(b));
                if !on_navigate(NavRequest { url, nav_id, history_nav, redirected, user_initiated }) {
                    args.SetCancel(true)?;
                }
                Ok(())
            })),
            &mut token,
        );

        // Frames (iframes) have their own, stricter rule (see nav::frame_allowed).
        let _ = core.add_FrameNavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let url = pwstr_string(|p| args.Uri(p));
                if !on_frame_navigate(url) {
                    args.SetCancel(true)?;
                }
                Ok(())
            })),
            &mut token,
        );

        // The engine never starts other apps by itself: mailto:/tel: links the user clicked are
        // handed over by Feather after asking, everything else stays blocked.
        if let Ok(w18) = core.cast::<ICoreWebView2_18>() {
            let _ = w18.add_LaunchingExternalUriScheme(
                &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            );
        }

        let _ = core.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(w) = sender {
                    on_source(pwstr_string(|p| w.Source(p)));
                }
                Ok(())
            })),
            &mut token,
        );

        // Pop-ups and links that open a new window become tabs. A pop-up stays linked to the
        // page that opened it, as in Chrome: sign-in windows ("Sign in with Google", Facebook,
        // Apple, payment pages) send their result back that way and then close. Links that open
        // a new tab have no such link unless the site asks for one (Chromium treats
        // target="_blank" as noopener), which stops "reverse tabnabbing". The tab is built
        // after this event returns (building a webview inside it would deadlock the engine), so
        // the request is held open with a deferral until `finish_popup`. wry has already marked
        // the request handled; without a new window it is refused.
        let _ = core.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                args.SetHandled(true)?;
                let url = pwstr_string(|p| args.Uri(p));
                let user_initiated = bool_of(|b| args.IsUserInitiated(b));
                let down = |vk: VIRTUAL_KEY| GetKeyState(vk.0 as i32) < 0;
                let background = down(VK_CONTROL) || down(VK_MBUTTON);
                let shaped = args.WindowFeatures().is_ok_and(|f| bool_of(|b| f.HasSize(b)) || bool_of(|b| f.HasPosition(b)));
                let named = args
                    .cast::<ICoreWebView2NewWindowRequestedEventArgs2>()
                    .is_ok_and(|a2| !pwstr_string(|p| a2.Name(p)).is_empty());
                let id = NEXT_POPUP.with(|n| n.replace(n.get() + 1));
                if on_popup(PopupRequest { id, url, user_initiated, background, script_window: shaped || named }) {
                    if let Ok(deferral) = args.GetDeferral() {
                        POPUPS.with(|p| p.borrow_mut().insert(id, (args.clone(), deferral)));
                    }
                }
                Ok(())
            })),
            &mut token,
        );

        let _ = core.add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                on_close();
                Ok(())
            })),
            &mut token,
        );

        // Downloads: Feather picks the file, shows the progress itself (the engine's own download
        // pop-up stays away) and keeps the engine's download to ask how far it is or to stop it.
        // wry's download handlers aren't used: they only tell start and end, by address, which
        // mixes up two downloads of the same address.
        if let Ok(w4) = core.cast::<ICoreWebView2_4>() {
            let on_end = std::rc::Rc::new(on_download_end);
            let _ = w4.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    args.SetHandled(true)?;
                    let mut start = || -> windows::core::Result<()> {
                        let op = args.DownloadOperation()?;
                        let url = pwstr_string(|p| op.Uri(p));
                        // A new try of a download the server broke off keeps its place in the list
                        // and its file.
                        let again = DOWNLOADS.with(|d| {
                            d.borrow()
                                .iter()
                                .find(|(_, t)| starting_over(&t.op) && pwstr_string(|p| t.op.Uri(p)) == url)
                                .map(|(id, t)| (*id, t.path.clone()))
                        });
                        let (id, path) = match again {
                            Some(again) => again,
                            None => {
                                let suggested = pwstr_string(|p| args.ResultFilePath(p)).into();
                                let Some(new) = on_download(DownloadRequest { url, suggested }) else {
                                    return args.SetCancel(true);
                                };
                                new
                            }
                        };
                        let ended = on_end.clone();
                        let this_try = op.as_raw() as usize;
                        let mut token = 0i64;
                        let set_up = args.SetResultFilePath(&HSTRING::from(path.as_os_str())).and_then(|_| {
                            op.add_StateChanged(
                                &StateChangedEventHandler::create(Box::new(move |op, _| {
                                    let Some(op) = op else { return Ok(()) };
                                    let latest = DOWNLOADS.with(|d| d.borrow().get(&id).is_some_and(|t| t.op.as_raw() as usize == this_try));
                                    if !latest {
                                        return Ok(()); // an earlier try, or a download already noted
                                    }
                                    let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
                                    op.State(&mut state)?;
                                    let end = if state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
                                        "done"
                                    } else if state == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                                        let mut why = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
                                        let _ = op.InterruptReason(&mut why);
                                        if why == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED { "cancelled" } else { "failed" }
                                    } else {
                                        return Ok(());
                                    };
                                    // Kept until Feather has noted the end (see `forget_download`), so a
                                    // progress check meanwhile sees it ended rather than gone.
                                    ended(id, end, bytes_received(&op));
                                    Ok(())
                                })),
                                &mut token,
                            )
                        });
                        if set_up.is_ok() {
                            DOWNLOADS.with(|d| {
                                let mut d = d.borrow_mut();
                                let mut earlier = Vec::new();
                                if let Some(before) = d.remove(&id) {
                                    earlier = before.earlier;
                                    earlier.push(before.op);
                                }
                                d.insert(id, Tracked { op, path, earlier });
                            });
                        } else {
                            on_end(id, "failed", 0);
                        }
                        set_up
                    };
                    if start().is_err() {
                        args.SetCancel(true)?; // never saved anywhere but where Feather said
                    }
                    Ok(())
                })),
                &mut token,
            );
        }

        let _ = core.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut nav_id = 0u64;
                let _ = args.NavigationId(&mut nav_id);
                if bool_of(|b| args.IsSuccess(b)) {
                    on_nav_done(nav_id, None);
                } else {
                    let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                    let _ = args.WebErrorStatus(&mut status);
                    on_nav_done(nav_id, Some(status.0));
                }
                Ok(())
            })),
            &mut token,
        );

        let _ = core.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(w) = sender {
                    on_fullscreen(bool_of(|b| w.ContainsFullScreenElement(b)));
                }
                Ok(())
            })),
            &mut token,
        );

        if let Ok(w8) = core.cast::<ICoreWebView2_8>() {
            let _ = w8.add_IsDocumentPlayingAudioChanged(
                &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(w) = sender.and_then(|s| s.cast::<ICoreWebView2_8>().ok()) {
                        on_audio(bool_of(|b| w.IsDocumentPlayingAudio(b)));
                    }
                    Ok(())
                })),
                &mut token,
            );
        }

        // Browser shortcuts work even while a web page has keyboard focus.
        let _ = controller.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                args.KeyEventKind(&mut kind)?;
                if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
                    return Ok(());
                }
                let mut vk = 0u32;
                args.VirtualKey(&mut vk)?;
                let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                let _ = args.PhysicalKeyStatus(&mut status);
                let repeat = status.WasKeyDown.as_bool();
                if let Some(cmd) = shortcut_for(vk) {
                    let repeat_ok = matches!(cmd, "next_tab" | "prev_tab");
                    if (!repeat || repeat_ok) && on_shortcut(cmd) {
                        args.SetHandled(true)?;
                    } else if repeat {
                        args.SetHandled(true)?;
                    }
                }
                Ok(())
            })),
            &mut token,
        );
    }
}

/// Maps a key press (with the modifier keys currently held) to a browser command.
/// Keys the engine already handles itself (reload, back/forward, find, print, zoom,
/// DevTools) are left alone.
pub fn shortcut_for(vk: u32) -> Option<&'static str> {
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
    let ctrl = down(VK_CONTROL);
    let shift = down(VK_SHIFT);
    let alt = down(VK_MENU);
    #[cfg(debug_assertions)]
    eprintln!("[key] vk={vk:#x} ctrl={ctrl} shift={shift} alt={alt}");
    let key = VIRTUAL_KEY(vk as u16);
    let letter = |c: u8| vk == c as u32;
    Some(match () {
        _ if ctrl && !alt && shift && letter(b'T') => "reopen_tab",
        _ if ctrl && !alt && shift && letter(b'N') => "new_incognito",
        _ if ctrl && !alt && shift && letter(b'B') => "toggle_bookmarks_bar",
        _ if ctrl && !alt && shift && letter(b'O') => "bookmarks",
        _ if ctrl && !alt && shift && letter(b'W') => "close_window",
        _ if ctrl && !alt && shift && key == VK_DELETE => "clear_data",
        _ if ctrl && !alt && shift && key == VK_TAB => "prev_tab",
        _ if ctrl && !alt && !shift && key == VK_TAB => "next_tab",
        _ if ctrl && !alt && key == VK_NEXT => "next_tab",
        _ if ctrl && !alt && key == VK_PRIOR => "prev_tab",
        _ if ctrl && !alt && !shift && letter(b'T') => "new_tab",
        _ if ctrl && !alt && !shift && letter(b'N') => "new_window",
        _ if ctrl && !alt && !shift && (letter(b'W') || key == VK_F4) => "close_tab",
        _ if ctrl && !alt && !shift && letter(b'L') => "focus_address",
        _ if alt && !ctrl && letter(b'D') => "focus_address",
        _ if !ctrl && !alt && !shift && key == VK_F6 => "focus_address",
        _ if ctrl && !alt && !shift && letter(b'D') => "bookmark",
        _ if ctrl && !alt && !shift && letter(b'H') => "history",
        _ if ctrl && !alt && !shift && letter(b'J') => "downloads",
        _ if alt && !ctrl && key == VK_HOME => "home",
        _ if !ctrl && !alt && !shift && key == VK_F11 => "fullscreen",
        _ if ctrl && !alt && !shift && (b'1'..=b'9').any(letter) => match vk as u8 {
            b'1' => "tab_1",
            b'2' => "tab_2",
            b'3' => "tab_3",
            b'4' => "tab_4",
            b'5' => "tab_5",
            b'6' => "tab_6",
            b'7' => "tab_7",
            b'8' => "tab_8",
            _ => "tab_last",
        },
        _ => return None,
    })
}

pub fn zoom_factor(wv: &WebView) -> f64 {
    let mut z = 1.0;
    unsafe {
        let _ = wv.controller().ZoomFactor(&mut z);
    }
    z
}

pub fn set_zoom(wv: &WebView, z: f64) {
    unsafe {
        let _ = wv.controller().SetZoomFactor(z.clamp(0.25, 5.0));
    }
}

pub fn set_muted(wv: &WebView, muted: bool) {
    unsafe {
        if let Ok(w8) = wv.webview().cast::<ICoreWebView2_8>() {
            let _ = w8.SetIsMuted(muted);
        }
    }
}

pub fn is_playing_audio(wv: &WebView) -> bool {
    unsafe {
        wv.webview()
            .cast::<ICoreWebView2_8>()
            .map(|w| bool_of(|b| w.IsDocumentPlayingAudio(b)))
            .unwrap_or(false)
    }
}

/// Opens the engine's find-in-page bar.
/// Opens the engine's find bar (used when Find comes from the toolbar or menu; Ctrl+F inside a
/// page opens it by itself). `owner` is the main window, so the bar can be given the keyboard.
pub fn find(wv: &WebView, owner: isize) -> bool {
    unsafe {
        let Ok(find) = wv.webview().cast::<ICoreWebView2_28>().and_then(|w| w.Find()) else { return false };
        let Ok(opts) = wv.environment().cast::<ICoreWebView2Environment15>().and_then(|e| e.CreateFindOptions()) else {
            return false;
        };
        let _ = opts.SetFindTerm(&HSTRING::from(""));
        let _ = opts.SetSuppressDefaultFindDialog(false);
        let _ = opts.SetShouldHighlightAllMatches(true);
        let done = FindStartCompletedHandler::create(Box::new(move |_| {
            focus_find_bar(owner);
            Ok(())
        }));
        find.Start(&opts, &done).is_ok()
    }
}

/// The find bar is a pop-up window the engine places over our main window. When Find is started
/// from code it does not take the keyboard by itself, so bring it forward.
fn focus_find_bar(owner: isize) {
    unsafe extern "system" fn each(h: HWND, data: LPARAM) -> BOOL {
        unsafe {
            let owned = GetWindow(h, GW_OWNER).is_ok_and(|o| o.0 as isize == data.0);
            if owned && IsWindowVisible(h).as_bool() {
                let mut buf = [0u16; 32];
                let n = GetClassNameW(h, &mut buf).max(0) as usize;
                if String::from_utf16_lossy(&buf[..n]) == "Chrome_WidgetWin_1" {
                    let _ = SetForegroundWindow(h);
                    return BOOL(0);
                }
            }
            BOOL(1)
        }
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(owner));
    }
}

/// Puts a hidden tab to sleep: its scripts and timers stop and its memory can be paged out.
/// The engine wakes it automatically when it becomes visible again.
pub fn try_suspend(wv: &WebView) {
    unsafe {
        if let Ok(w3) = wv.webview().cast::<ICoreWebView2_3>() {
            let _ = w3.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))));
        }
    }
}

pub fn stop(wv: &WebView) {
    unsafe {
        let _ = wv.webview().Stop();
    }
}

pub fn resume(wv: &WebView) {
    unsafe {
        if let Ok(w3) = wv.webview().cast::<ICoreWebView2_3>() {
            let _ = w3.Resume();
        }
    }
}

/// Clears cookies, cache, site storage and form data for the normal (non-incognito) profile.
pub fn clear_browsing_data(wv: &WebView) {
    unsafe {
        if let Ok(p2) = wv
            .webview()
            .cast::<ICoreWebView2_13>()
            .and_then(|w| w.Profile())
            .and_then(|p| p.cast::<ICoreWebView2Profile2>())
        {
            let _ = p2.ClearBrowsingDataAll(&ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(()))));
        }
    }
}

/// Process ids of every engine process (browser, GPU, renderers, utilities).
pub fn engine_pids(wv: &WebView) -> Vec<u32> {
    let mut pids = Vec::new();
    unsafe {
        if let Ok(list) = wv.environment().cast::<ICoreWebView2Environment8>().and_then(|e| e.GetProcessInfos()) {
            let mut n = 0u32;
            let _ = list.Count(&mut n);
            for i in 0..n {
                if let Ok(info) = list.GetValueAtIndex(i) {
                    let mut pid = 0i32;
                    if info.ProcessId(&mut pid).is_ok() && pid > 0 {
                        pids.push(pid as u32);
                    }
                }
            }
        }
    }
    pids
}

/// Total RAM (working set) used by Feather and its engine processes, in bytes.
pub fn memory_bytes(pids: &[u32]) -> u64 {
    let mut total = 0u64;
    unsafe {
        total += working_set(GetCurrentProcess());
        for &pid in pids {
            if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, false, pid) {
                total += working_set(h);
                let _ = CloseHandle(h);
            }
        }
    }
    total
}

/// Private working set: RAM used only by this process (what Task Manager's "Memory" column
/// shows). Shared Windows/engine DLL pages are not counted again for every process.
unsafe fn working_set(h: windows::Win32::Foundation::HANDLE) -> u64 {
    let mut c = PROCESS_MEMORY_COUNTERS_EX2::default();
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    let ok = unsafe { K32GetProcessMemoryInfo(h, &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, size) }.as_bool();
    if ok { c.PrivateWorkingSetSize as u64 } else { 0 }
}

/// Moves the memory of Feather and its engine processes out of RAM. Windows keeps those pages
/// in its compressed memory store and brings them back instantly when they are touched.
pub fn compress_memory(pids: &[u32]) {
    unsafe {
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
        for &pid in pids {
            if let Ok(h) = OpenProcess(PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let _ = K32EmptyWorkingSet(h);
                let _ = CloseHandle(h);
            }
        }
    }
}

/// Shows or hides a web view, but only when that changes something. Showing a view that is
/// already shown still goes through ShowWindow and the engine, once per keystroke while the
/// address suggestions are open, which can pull the keyboard focus out of the address bar.
pub fn set_shown(wv: &WebView, visible: bool) {
    use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    if unsafe { IsWindowVisible(wv.hwnd()) }.as_bool() != visible {
        let _ = wv.set_visible(visible);
    }
}

/// Keeps the toolbar above the page while the address suggestions are open.
pub fn raise(wv: &WebView) {
    unsafe {
        let _ = SetWindowPos(wv.hwnd(), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// True when the keyboard focus is on the main window itself rather than inside one of its web
/// views. Windows leaves it there after Alt+Tab or a taskbar click; a click on a page moves it in.
pub fn focus_on_frame(owner: isize) -> bool {
    let f = unsafe { GetFocus() };
    f.0.is_null() || f.0 as isize == owner
}

/// Pressing Alt (or F10) on its own puts a window into Windows' menu mode. Feather has no menu bar,
/// so nothing would show, and every key typed afterwards would be swallowed until Esc or a click.
/// The main window ignores that; Alt+Space still opens the window menu.
pub fn ignore_lone_alt(hwnd: isize) {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{SC_KEYMENU, WM_SYSCOMMAND};
    unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
        if msg == WM_SYSCOMMAND && (wp.0 & 0xFFF0) == SC_KEYMENU as usize && lp.0 == 0 {
            return LRESULT(0);
        }
        unsafe { DefSubclassProc(h, msg, wp, lp) }
    }
    unsafe {
        let _ = SetWindowSubclass(HWND(hwnd as _), Some(proc), 0xFEA7, 0);
    }
}

/// Asks Windows 11 for rounded window corners on Feather's frameless window (older Windows
/// ignores it).
pub fn round_corners(hwnd: isize) {
    use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
    let pref = DWMWCP_ROUND;
    unsafe {
        let _ = DwmSetWindowAttribute(HWND(hwnd as _), DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as _, size_of_val(&pref) as u32);
    }
}

/// Turns off the engine's support for the CSS `app-region`, which wry turns on for every view. In a
/// web page it would let a site make part of itself move Feather's window. In the toolbar, which
/// moves the window itself (see toolbar.js), the engine would add a window for each piece of the
/// title-bar area and re-place them all every time the toolbar changes; that can feed on itself and
/// keep Feather too busy to respond (it did while the downloads panel showed progress).
pub fn ignore_app_region(wv: &WebView) {
    unsafe {
        if let Ok(s9) = wv.webview().Settings().and_then(|s| s.cast::<ICoreWebView2Settings9>()) {
            let _ = s9.SetIsNonClientRegionSupportEnabled(false);
        }
    }
}

/// Where a press on the window's own frame took hold of it.
pub enum Grab {
    /// The title bar: the window moves.
    Move,
    Top,
    TopLeft,
    TopRight,
}

/// Hands a press on the window's frame to the system, which then moves or resizes the window
/// until the mouse button is let go (with snapping to screen edges), as with a real title bar.
/// Only while the button is still down: the request comes from a page, a moment later, and a
/// move started with the button already up would never end. tao's `drag_window` doesn't check,
/// and then ignores every later drag of that window.
pub fn grab(owner: isize, how: Grab) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, ReleaseCapture, VK_LBUTTON, VK_RBUTTON};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, PostMessageW, HTCAPTION, HTTOP, HTTOPLEFT, HTTOPRIGHT, SM_SWAPBUTTON, WM_NCLBUTTONDOWN,
    };
    let hit = match how {
        Grab::Move => HTCAPTION,
        Grab::Top => HTTOP,
        Grab::TopLeft => HTTOPLEFT,
        Grab::TopRight => HTTOPRIGHT,
    };
    unsafe {
        // The main button is the right one when the buttons are swapped.
        let main = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
        if GetAsyncKeyState(main.0 as i32) >= 0 {
            return; // let go already
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let _ = ReleaseCapture(); // the page holds the mouse while the button is down
        let at = (at.x as u16 as u32 | (at.y as u16 as u32) << 16) as isize;
        let _ = PostMessageW(Some(HWND(owner as _)), WM_NCLBUTTONDOWN, WPARAM(hit as usize), LPARAM(at));
    }
}

/// Opens the window menu (Restore, Move, Size, Minimize, Maximize, Close) at the pointer, as a
/// right-click on a title bar does.
pub fn window_menu(owner: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{
        EnableMenuItem, GetSystemMenu, IsZoomed, PostMessageW, TrackPopupMenu, MF_BYCOMMAND, MF_ENABLED, MF_GRAYED,
        SC_CLOSE, SC_MAXIMIZE, SC_MINIMIZE, SC_MOVE, SC_RESTORE, SC_SIZE, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_SYSCOMMAND,
    };
    let hwnd = HWND(owner as _);
    unsafe {
        let menu = GetSystemMenu(hwnd, false);
        if menu.is_invalid() {
            return;
        }
        let zoomed = IsZoomed(hwnd).as_bool();
        for (item, on) in [(SC_RESTORE, zoomed), (SC_MOVE, !zoomed), (SC_SIZE, !zoomed), (SC_MINIMIZE, true), (SC_MAXIMIZE, !zoomed), (SC_CLOSE, true)] {
            let _ = EnableMenuItem(menu, item, MF_BYCOMMAND | if on { MF_ENABLED } else { MF_GRAYED });
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, None, hwnd, None).0;
        if chosen != 0 {
            let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(chosen as usize), LPARAM(0));
        }
    }
}

/// The pointer's position on screen, in physical pixels.
pub fn cursor_pos() -> (i32, i32) {
    let mut p = windows::Win32::Foundation::POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

/// True while the primary mouse button is held down (the right one when the buttons are swapped
/// in Windows' settings).
pub fn left_button_down() -> bool {
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let vk = if swapped { VK_RBUTTON } else { VK_LBUTTON };
    unsafe { GetAsyncKeyState(vk.0 as i32) < 0 }
}

pub fn escape_down() -> bool {
    unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) < 0 }
}

/// The top-level window in front at a point on screen (physical pixels), passing over `skip`,
/// hidden and minimized windows, click-through overlays and windows on other virtual desktops.
pub fn window_at(pt: (i32, i32), skip: isize) -> Option<isize> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    struct Find {
        pt: (i32, i32),
        skip: isize,
        found: isize,
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let f = unsafe { &mut *(lp.0 as *mut Find) };
        unsafe {
            if h.0 as isize == f.skip || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                return BOOL(1);
            }
            if GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 != 0 {
                return BOOL(1);
            }
            let mut cloaked = 0u32;
            let size = std::mem::size_of::<u32>() as u32;
            if DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as _, size).is_ok() && cloaked != 0 {
                return BOOL(1);
            }
            let mut r = RECT::default();
            if GetWindowRect(h, &mut r).is_ok() && f.pt.0 >= r.left && f.pt.0 < r.right && f.pt.1 >= r.top && f.pt.1 < r.bottom {
                f.found = h.0 as isize;
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut f = Find { pt, skip, found: 0 };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut f as *mut Find as isize));
    }
    (f.found != 0).then_some(f.found)
}

/// Tells a web view its window moved, so the lists and pickers its page opens (a <select>, a date
/// picker) appear next to the page rather than where the window used to be.
pub fn notify_moved(wv: &WebView) {
    unsafe {
        let _ = wv.controller().NotifyParentWindowPositionChanged();
    }
}

/// True while a mouse button is held down, i.e. the window is being activated by a click.
pub fn mouse_button_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2,
    };
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2]
        .iter()
        .any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0)
}

pub fn confirm(owner: isize, title: &str, text: &str) -> bool {
    let t = HSTRING::from(text);
    let c = HSTRING::from(title);
    unsafe { MessageBoxW(Some(HWND(owner as _)), &t, &c, MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) == IDYES }
}

/// Hands a mailto:/tel: link to the default app (after the user agreed). Only those two
/// schemes, and escaped first, so the link can't add arguments to the app's command line.
pub fn open_external(url: &str) {
    let scheme = crate::nav::scheme_of(url);
    if scheme != "mailto" && scheme != "tel" {
        return;
    }
    let u = HSTRING::from(crate::nav::escape_external(url));
    let verb = HSTRING::from("open");
    unsafe {
        ShellExecuteW(None, &verb, &u, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

/// Opens a file with the app Windows uses for it. Windows still knows the file came from the web
/// (the engine marks downloads), so its own checks apply. It runs aside, because Windows may ask
/// something first; `failed` hears if nothing could open the file.
pub fn open_file(path: &std::path::Path, failed: impl FnOnce() + Send + 'static) {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    let file = HSTRING::from(path.as_os_str());
    std::thread::spawn(move || unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = ShellExecuteW(None, PCWSTR::null(), &file, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
        // 32 and less are errors; 5 is also what saying no to Windows' own question gives.
        if (result.0 as isize) <= 32 && result.0 as isize != 5 {
            failed();
        }
        if com.is_ok() {
            CoUninitialize();
        }
    });
}

/// Opens the file's folder with the file selected, through the Windows shell itself: no program
/// is started by name (so a downloaded "explorer.exe" can never run), and the file is never opened.
pub fn show_in_folder(path: &std::path::Path) {
    use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
    let p = HSTRING::from(path.as_os_str());
    unsafe {
        let pidl = ILCreateFromPathW(&p);
        if pidl.is_null() {
            return;
        }
        let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
        ILFree(Some(pidl));
    }
}
