//! Feather: a tiny, private, low-memory web browser.
//!
//! The windows, tabs and toolbars are Rust; pages are rendered by WebView2, the Chromium engine
//! built into Windows and kept up to date by Microsoft. Every tab, in every window, shares one
//! engine instance, so a tab can move to another window with its page still running.

// A Windows app, never a console program: no black console window opens with it, in any build.
// (Debug logging still works when stderr is redirected to a file.)
#![cfg_attr(not(test), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("Feather runs on Windows: it uses the WebView2 (Chromium) engine.");

mod ads;
mod engine;
mod instance;
mod nav;
mod pages;
mod store;

use serde::Deserialize;
use serde_json::json;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use store::{SessionTab, SessionWindow, SharedStore, Store};
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows, WindowExtWindows};
use tao::window::{Fullscreen, Icon, Window, WindowBuilder};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment;
use wry::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
use wry::http::Request;
use wry::{MemoryUsageLevel, PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

type TabId = u64;
type WinId = u32;
type Target = EventLoopWindowTarget<Ev>;

const TICK: Duration = Duration::from_secs(3);
// Toolbar rows; they must match ui/toolbar.css.
const NAV_BAR: f64 = 44.0;
const BOOKMARKS_BAR: f64 = 28.0;
const TAB_STRIP: f64 = 34.0;
const NOTICE_W: f64 = 540.0;
const NOTICE_H: f64 = 46.0;
/// A new window's size, in logical pixels.
const WINDOW_SIZE: (f64, f64) = (1280.0, 820.0);
const SLEEP_AFTER: Duration = Duration::from_secs(20);
/// A background tab that was busy lately (a live connection, playing media) is asked again this often.
const LIVE_RECHECK: Duration = Duration::from_secs(15);
/// A tab still counts as busy this long after its sound stopped or its page last said it was busy:
/// the gap between two videos or songs, an ad starting, buffering, a chat reconnecting.
const BUSY_GRACE: Duration = Duration::from_secs(60);
/// A tab that hasn't answered within this time is asked again.
const LIVE_ANSWER_WAIT: Duration = Duration::from_secs(10);
/// A page that opened a pop-up (a sign-in window) stays awake while the pop-up is open, up to this
/// long: it has to receive the result and finish the sign-in, often while you are still in the
/// pop-up typing a password or a code.
const POPUP_WAIT: Duration = Duration::from_secs(15 * 60);
/// How long a decoy window lives (see App::decoy).
const DECOY_LIFE: Duration = Duration::from_secs(4);
const ZOOM_STEPS: &[f64] = &[0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0];
/// How often a window carrying a dragged tab catches up with the pointer.
const DRAG_STEP: Duration = Duration::from_millis(8);
/// How often a running download's progress is refreshed.
const PROGRESS_STEP: Duration = Duration::from_millis(500);
/// A window a tab was pulled into hangs from the pointer this far below its top edge, in the
/// address bar row.
const DRAG_GRAB_Y: f64 = 22.0;

#[derive(Debug)]
enum Ev {
    /// A message from a window's toolbar.
    Ui(WinId, String),
    Page(TabId, String),
    Title(TabId, String),
    /// The new page has committed: from now on it is what the tab shows.
    LoadStarted(TabId, String),
    LoadFinished(TabId, String),
    /// A navigation was allowed to start. The address bar keeps showing the current page until
    /// the new one commits, so a page can't put another site's address over its own content.
    NavStart(TabId),
    /// The shown page's address changed (also for same-page history changes).
    Source(TabId, String),
    Load(TabId, String),
    /// Show the warning page for this http URL; `true` when https had a certificate problem.
    Insecure(TabId, String, bool),
    External(TabId, String),
    /// A page opened a pop-up or a new-tab link; `request` is the engine's pending request
    /// (see engine::finish_popup).
    Popup { from: TabId, url: String, background: bool, request: u64, script_window: bool },
    /// Whose page, the window's address, and whether it was an ad.
    PopupBlocked(TabId, String, bool),
    /// A pop-up ad was held back, and its page is waiting for the window: a decoy goes to it.
    Decoy(TabId, u64),
    /// A page asked to close its tab (a sign-in pop-up that is done).
    CloseRequested(TabId),
    Blocked(TabId, String),
    /// A download started (the store has it already, under this id).
    Download(TabId, u64),
    /// A download ended: "done", "failed" or "cancelled", and the bytes saved.
    DownloadEnd(u64, &'static str, u64),
    /// Windows couldn't open a downloaded file.
    OpenFailed(WinId),
    /// A menu command, as "<window id>:<command>".
    Cmd(String),
    /// A keyboard shortcut pressed inside a page.
    TabCmd(TabId, String),
    PageFullscreen(TabId, bool),
    Audio(TabId, bool),
    /// A background tab's answer: does its page hold a live connection or play sound or video?
    Live(TabId, bool),
    /// Some window came to the front: refresh the window buttons' active look.
    Foreground,
    /// Links handed over by another copy of Feather (see instance.rs).
    Open(Vec<String>),
    /// Setup asks Feather to quit before it replaces it: every window closes and its tabs are saved.
    Quit,
    /// A carried tab was let go over a window's toolbar, which worked out where it goes.
    Dropped { tab: TabId, from: WinId, to: WinId, index: usize },
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum UiMsg {
    Ready,
    Navigate { text: String },
    Select { id: TabId },
    Close { id: TabId },
    Mute { id: TabId },
    Run { name: String },
    Menu { x: f64, y: f64 },
    /// A right-click on a tab.
    TabMenu { id: TabId, x: f64, y: f64 },
    /// A tab was dragged to another place in the tab strip.
    MoveTab { id: TabId, index: usize },
    /// A tab was pulled out of the tab strip, the pointer `x` pixels from the window's left edge.
    Detach { id: TabId, x: f64 },
    Suggest { text: String },
    Dropdown { height: f64 },
    /// The downloads panel: open a saved file, show it in its folder, start a failed download
    /// again, or stop a running one.
    DownloadOpen { id: u64 },
    DownloadRetry { id: u64 },
    /// The panel opened: files may have been moved or deleted since it was last filled.
    DownloadsLook,
    DownloadShow { id: u64 },
    DownloadCancel { id: u64 },
    /// "Open" on the note about a pop-up ad: Feather got it wrong, open the window after all.
    OpenBlocked,
    Open { url: String, #[serde(default)] new_tab: bool },
    /// The toolbar's own window buttons: close, minimize, zoom, and resizing from the top edge.
    Window { action: String, #[serde(default)] dir: String },
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum PageMsg {
    Navigate { text: String },
    Open { url: String, #[serde(default)] new_tab: bool },
    OpenPage { page: String },
    HistoryRemove { url: String },
    HistoryClear,
    BookmarkRemove { url: String },
    DownloadOpen { id: u64 },
    DownloadRetry { id: u64 },
    DownloadShow { id: u64 },
    DownloadCancel { id: u64 },
    DownloadsClear,
    Set { key: String, value: serde_json::Value },
    ClearData,
    AllowHttp { url: String },
    GoBack,
}

struct Tab {
    id: TabId,
    incognito: bool,
    url: String,
    title: String,
    loading: bool,
    audio: bool,
    muted: bool,
    webview: Option<WebView>,
    gate: Arc<nav::TabGate>,
    /// The window the tab is in, for the questions its page can bring up (it changes when the
    /// tab moves to another window).
    owner: Arc<AtomicIsize>,
    hidden_since: Option<Instant>,
    suspended: bool,
    /// Running at the engine's low memory target (hidden and silent).
    low_mem: bool,
    /// Feather asked the page whether it is busy, and is waiting for the answer.
    live_asked: Option<Instant>,
    /// When Feather last asked.
    asked_at: Option<Instant>,
    /// When the page last said it is busy: a live connection (chat, a call, a live feed) or media
    /// playing.
    live_seen: Option<Instant>,
    /// When sound last came out of the tab.
    audio_seen: Option<Instant>,
    /// The tab whose page opened this one: it gets the focus back when this tab closes itself.
    /// For a pop-up window (a sign-in window), also when it opened: the opener stays awake
    /// meanwhile (see POPUP_WAIT). Links opening in a new tab don't keep their page awake.
    opener: Option<(TabId, Option<Instant>)>,
    /// A pop-up whose page the engine is about to hand over: the tab's webview is built empty and
    /// becomes that window (see engine::finish_popup).
    adopt: Option<u64>,
}

impl Tab {
    fn new(id: TabId, incognito: bool, url: String, title: String) -> Self {
        Self {
            id,
            incognito,
            url,
            title,
            loading: false,
            audio: false,
            muted: false,
            webview: None,
            gate: Arc::new(nav::TabGate::default()),
            owner: Arc::new(AtomicIsize::new(0)),
            hidden_since: Some(Instant::now()),
            suspended: false,
            low_mem: false,
            live_asked: None,
            asked_at: None,
            live_seen: None,
            audio_seen: None,
            opener: None,
            adopt: None,
        }
    }

    fn display_title(&self) -> String {
        if !self.title.trim().is_empty() {
            return self.title.clone();
        }
        if nav::internal_page(&self.url) == Some("newtab") || self.url.is_empty() {
            return "New Tab".into();
        }
        nav::host_of(&self.url).unwrap_or_else(|| self.url.clone())
    }

    /// Playing sound now, or a moment ago (the gap between two videos or songs counts as playing).
    fn playing(&self) -> bool {
        self.audio
            || self.audio_seen.is_some_and(|at| at.elapsed() < BUSY_GRACE)
            || self.webview.as_ref().is_some_and(engine::is_playing_audio)
    }

    /// Hides the tab's page and lowers its memory target, unless it is playing sound (music or
    /// video keeps its full budget so it never stutters; the memory saver lowers it later).
    fn hide(&mut self) {
        let Some(wv) = &self.webview else { return };
        engine::set_shown(wv, false);
        if !self.low_mem && !self.playing() {
            let _ = wv.set_memory_usage_level(MemoryUsageLevel::Low);
            self.low_mem = true;
        }
    }
}

/// Remembers a closed tab for Ctrl+Shift+T (never incognito ones).
fn remember(closed: &mut Vec<(String, String)>, tab: &Tab) {
    if !tab.incognito && web_or_file(&tab.url) {
        closed.push((tab.url.clone(), tab.title.clone()));
        if closed.len() > 25 {
            closed.remove(0);
        }
    }
}

/// One Feather window: its toolbar and its tabs. Fields drop in order, so the pages and the
/// toolbar close before the window that holds them.
struct Win {
    id: WinId,
    tabs: Vec<Tab>,
    ui: WebView,
    window: Window,
    store: SharedStore,
    active: usize,
    dropdown: f64,
    fullscreen: bool,
    page_fullscreen: bool,
    minimized_since: Option<Instant>,
    refocus_at: Option<Instant>,
    /// While set, a "press Esc to exit full screen" notice shows over the page.
    notice_until: Option<Instant>,
    /// Toolbar height the views were last laid out for.
    last_top: Cell<f64>,
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { position: LogicalPosition::new(x, y).into(), size: LogicalSize::new(w.max(0.0), h.max(0.0)).into() }
}

/// Where downloads are saved: the user's Downloads folder. Debug builds can use another one, so
/// tests don't fill yours.
fn download_dir() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("FEATHER_DOWNLOAD_DIR") {
        return Some(PathBuf::from(dir));
    }
    dirs::download_dir()
}

/// Cleans a download's file name and keeps it inside the user's Downloads folder, under a name no
/// file there and no running download (`taken`) has.
fn safe_download_path(suggested: &Path, taken: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let dir = download_dir()?;
    let raw = suggested.file_name()?.to_string_lossy().into_owned();
    let mut name: String = raw
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .collect();
    name = name.trim().trim_end_matches(['.', ' ']).to_string();
    if name.is_empty() {
        name = "download".into();
    }
    let stem_upper = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2",
        "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem_upper.as_str()) {
        name.insert(0, '_');
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (name[..i].to_string(), name[i..].to_string()),
        _ => (name.clone(), String::new()),
    };
    let stem: String = stem.chars().take(150).collect();
    let ext: String = ext.chars().take(20).collect();
    let mut candidate = dir.join(format!("{stem}{ext}"));
    let mut n = 1;
    while (candidate.exists() || taken(&candidate)) && n < 1000 {
        candidate = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    Some(candidate)
}

/// File types Windows can run or that can start programs: downloads of these need a yes first.
fn runs_code(path: &Path) -> bool {
    const TYPES: &[&str] = &[
        "exe", "msi", "msp", "mst", "msix", "msixbundle", "appx", "appxbundle", "appinstaller", "application", "bat", "cmd",
        "com", "scr", "pif", "cpl", "dll", "ocx", "sys", "drv", "ps1", "psm1", "psd1", "vb", "vbs", "vbe", "js", "jse", "wsf",
        "wsh", "wsc", "ws", "hta", "lnk", "url", "scf", "reg", "inf", "msc", "jar", "gadget", "chm", "iso", "img", "vhd",
        "vhdx", "settingcontent-ms", "library-ms", "search-ms", "xll", "py", "pyw",
    ];
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| TYPES.contains(&e.as_str()))
}

fn web_or_file(url: &str) -> bool {
    matches!(nav::scheme_of(url).as_str(), "http" | "https" | "file") && !nav::is_internal(url)
}

/// A Feather window: no Windows title bar (the toolbar is the top of the window, with its own
/// window buttons), while Windows still draws the shadow and handles snapping and resizing at the
/// edges. The logo, from the icon resource build.rs links in (feather.rc), shows in Alt+Tab and
/// the taskbar.
fn window_builder() -> WindowBuilder {
    WindowBuilder::new()
        .with_title("Feather")
        .with_inner_size(LogicalSize::new(WINDOW_SIZE.0, WINDOW_SIZE.1))
        .with_min_inner_size(LogicalSize::new(520.0, 360.0))
        .with_decorations(false)
        .with_undecorated_shadow(true)
        .with_window_icon(Icon::from_resource(1, None).ok())
        .with_taskbar_icon(Icon::from_resource(1, None).ok())
}

/// Builds a window's toolbar (feather://ui). Its messages reach Feather tagged with the window.
fn build_toolbar(builder: WebViewBuilder<'_>, window: &Window, wid: WinId, proxy: &EventLoopProxy<Ev>) -> wry::Result<WebView> {
    let (w, _) = logical_size(window);
    let p = proxy.clone();
    let ui = builder
        .with_https_scheme(true)
        .with_browser_accelerator_keys(false)
        .with_default_context_menus(false)
        .with_hotkeys_zoom(false)
        .with_devtools(false)
        // See-through where the toolbar draws nothing: only around the downloads panel's card (see
        // .see-through in toolbar.css).
        .with_transparent(true)
        .with_bounds(rect(0.0, 0.0, w, NAV_BAR))
        .with_custom_protocol("feather".into(), |_, req| pages::serve_ui(req))
        .with_ipc_handler(move |req: Request<String>| {
            if req.uri().to_string().starts_with(nav::UI) {
                let _ = p.send_event(Ev::Ui(wid, req.into_body()));
            }
        })
        .with_url(nav::UI)
        .build_as_child(window)?;
    engine::harden(&ui, false, "strict");
    engine::ignore_app_region(&ui);
    engine::lock_ui_navigation(&ui);
    Ok(ui)
}

impl Win {
    fn new(id: WinId, window: Window, ui: WebView, store: SharedStore) -> Self {
        engine::ignore_lone_alt(window.hwnd());
        engine::round_corners(window.hwnd());
        Self {
            id,
            tabs: Vec::new(),
            ui,
            window,
            store,
            active: 0,
            dropdown: 0.0,
            fullscreen: false,
            page_fullscreen: false,
            minimized_since: None,
            refocus_at: None,
            notice_until: None,
            last_top: Cell::new(-1.0),
        }
    }

    fn hwnd(&self) -> isize {
        self.window.hwnd()
    }

    fn index_of(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    fn active_wv(&self) -> Option<&WebView> {
        self.active_tab().and_then(|t| t.webview.as_ref())
    }

    // ---------- layout ----------

    fn toolbar_height(&self) -> f64 {
        if self.fullscreen || self.page_fullscreen {
            return 0.0;
        }
        let bar = {
            let s = self.store.lock().unwrap();
            // An empty favorites bar would only take up room, so it waits for the first bookmark.
            if s.settings.show_bookmarks_bar && !s.bookmarks.is_empty() { BOOKMARKS_BAR } else { 0.0 }
        };
        // Like Safari, the tab bar only shows once a second tab is open.
        let strip = if self.tabs.len() > 1 { TAB_STRIP } else { 0.0 };
        NAV_BAR + bar + strip
    }

    fn content_rect(&self) -> Rect {
        let (w, h) = logical_size(&self.window);
        let top = self.toolbar_height();
        rect(0.0, top, w, h - top)
    }

    fn layout(&self) {
        let (w, h) = logical_size(&self.window);
        let top = self.toolbar_height();
        self.last_top.set(top);
        let content = self.content_rect();
        for (i, t) in self.tabs.iter().enumerate() {
            if let Some(wv) = &t.webview {
                if i == self.active {
                    let _ = wv.set_bounds(content);
                    engine::set_shown(wv, true);
                } else {
                    engine::set_shown(wv, false);
                }
            }
        }
        if top == 0.0 && self.notice_until.is_some() {
            // Full screen: the toolbar shrinks to a notice above the page, so a page can't draw
            // a fake address bar without the user knowing they are in full screen.
            let nw = NOTICE_W.min(w);
            let _ = self.ui.set_bounds(rect((w - nw) / 2.0, 16.0, nw, NOTICE_H));
            engine::set_shown(&self.ui, true);
            engine::raise(&self.ui);
        } else {
            let ui_h = if top > 0.0 { (top + self.dropdown).min(h) } else { 0.0 };
            let _ = self.ui.set_bounds(rect(0.0, 0.0, w, ui_h));
            engine::set_shown(&self.ui, top > 0.0);
        }
    }

    /// If a point on screen (physical pixels) is over this window's toolbar, how far it is from
    /// the window's left edge in toolbar pixels.
    fn toolbar_x(&self, pt: (i32, i32)) -> Option<f64> {
        let top = self.toolbar_height();
        if top == 0.0 || self.window.is_minimized() {
            return None;
        }
        let origin = self.window.inner_position().ok()?;
        let scale = self.window.scale_factor();
        let (x, y) = ((pt.0 - origin.x) as f64 / scale, (pt.1 - origin.y) as f64 / scale);
        let (w, _) = logical_size(&self.window);
        (x >= 0.0 && x < w && y >= 0.0 && y < top).then_some(x)
    }

    /// Tells the engine the window moved, so the lists and pickers a page opens (a <select>,
    /// a date picker) appear next to it rather than where the window used to be.
    fn notify_moved(&self) {
        engine::notify_moved(&self.ui);
        if let Some(wv) = self.active_wv() {
            engine::notify_moved(wv);
        }
    }

    /// Shows the full-screen notice for a few seconds.
    fn fullscreen_notice(&mut self, text: &str) {
        self.notice_until = Some(Instant::now() + Duration::from_millis(4000));
        let _ = self.ui.evaluate_script(&format!("window.feather&&feather.notice({})", json!(text)));
        self.layout();
    }

    fn end_notice(&mut self) {
        self.notice_until = None;
        let _ = self.ui.evaluate_script("window.feather&&feather.notice(null)");
        self.layout();
    }

    fn apply_fullscreen(&self) {
        let on = self.fullscreen || self.page_fullscreen;
        self.window.set_fullscreen(on.then(|| Fullscreen::Borderless(None)));
        self.layout();
    }

    // ---------- toolbar ----------

    fn push_state(&self, ram: u64) {
        let Some(tab) = self.active_tab() else { return };
        let (bookmarked, bar) = {
            let s = self.store.lock().unwrap();
            let bar: Option<Vec<serde_json::Value>> = (s.settings.show_bookmarks_bar && !s.bookmarks.is_empty())
                .then(|| s.bookmarks.iter().take(40).map(|b| json!({"title": b.title, "url": b.url})).collect());
            (s.is_bookmarked(&tab.url), bar)
        };
        let (can_back, can_forward) = tab
            .webview
            .as_ref()
            .map(|wv| (wv.can_go_back().unwrap_or(false), wv.can_go_forward().unwrap_or(false)))
            .unwrap_or((false, false));
        let state = json!({
            "tabs": self.tabs.iter().map(|t| json!({
                "id": t.id,
                "title": t.display_title(),
                "loading": t.loading,
                "incognito": t.incognito,
                "asleep": t.webview.is_none() || t.suspended,
                "audio": t.audio,
                "muted": t.muted,
                "internal": nav::is_internal(&t.url),
            })).collect::<Vec<_>>(),
            "active": tab.id,
            "url": nav::display(&tab.url),
            "security": nav::security(&tab.url),
            "loading": tab.loading,
            "canBack": can_back,
            "canForward": can_forward,
            "bookmarked": bookmarked,
            "canBookmark": web_or_file(&tab.url),
            "incognito": tab.incognito,
            "bookmarksBar": bar,
            "ram": ram,
        });
        let _ = self.ui.evaluate_script(&format!("window.feather&&feather.state({state})"));
        self.window.set_title(&format!("{} - Feather", tab.display_title()));
        // A second tab or a first bookmark changes the toolbar's height.
        if self.toolbar_height() != self.last_top.get() {
            self.layout();
        }
    }

    /// Tells the toolbar whether the window is maximized and in front, for its window buttons.
    fn push_frame(&self) {
        let (maximized, active) = (self.window.is_maximized(), engine::is_foreground(self.hwnd()));
        let _ = self.ui.evaluate_script(&format!("window.feather&&feather.frame({maximized},{active})"));
    }

    fn toast(&self, msg: &str) {
        let _ = self.ui.evaluate_script(&format!("window.feather&&feather.toast({})", json!(msg)));
    }

    /// A note with a button that sends the toolbar message `cmd` back.
    fn toast_with(&self, msg: &str, button: &str, cmd: &str) {
        let _ = self.ui.evaluate_script(&format!("window.feather&&feather.toast({},{},{})", json!(msg), json!(button), json!(cmd)));
    }

    /// Like `toast`, but not while the downloads panel is open: it already shows this.
    fn download_toast(&self, msg: &str) {
        let _ = self.ui.evaluate_script(&format!("window.feather&&feather.downloadToast({})", json!(msg)));
    }

    /// Shows or clears (None) where a tab carried over this window would land.
    fn drop_hint(&self, x: Option<f64>) {
        let arg = x.map_or_else(|| "null".to_string(), |x| format!("{x:.0}"));
        let _ = self.ui.evaluate_script(&format!("window.feather&&feather.dropHint({arg})"));
    }

    fn focus_address(&self) {
        let _ = self.ui.focus();
        let _ = self.ui.evaluate_script("window.feather&&feather.focusAddress()");
    }

    /// Runs when the window comes back to the front (after a click: shortly after). If Windows left
    /// the keyboard on the bare window, give it to the page, or to the address bar on a new tab.
    /// If the user clicked into a page or the toolbar, that already has focus and is left alone.
    fn restore_focus(&self) {
        if !engine::focus_on_frame(self.hwnd()) {
            return;
        }
        let Some(tab) = self.active_tab() else { return };
        #[cfg(debug_assertions)]
        eprintln!("[focus] window {}: focus was on the frame, restoring", self.id);
        if nav::internal_page(&tab.url) == Some("newtab") || tab.webview.is_none() {
            self.focus_address();
        } else if let Some(wv) = &tab.webview {
            let _ = wv.focus();
        }
    }

    /// The ⋯ menu. Its commands come back as Ev::Cmd("<window id>:<command>").
    fn show_menu(&self, x: f64, y: f64, windows: usize) {
        use muda::{CheckMenuItem, ContextMenu, MenuItem, PredefinedMenuItem, Submenu};
        let url = self.active_tab().map(|t| t.url.clone()).unwrap_or_default();
        let (bar_shown, ads_on, ads_here) = {
            let s = self.store.lock().unwrap();
            (s.settings.show_bookmarks_bar, s.settings.block_ads, ads::allowed_on(&url, s.ads_allowed()))
        };
        let ads_apply = ads_on && ads::site_key(&url).is_some();
        let m = Submenu::new("", true);
        let item = |id: &str, text: &str| MenuItem::with_id(format!("{}:{id}", self.id), text, true, None);
        let sep = || PredefinedMenuItem::separator();
        let items: Vec<Box<dyn muda::IsMenuItem>> = vec![
            Box::new(item("new_tab", "New tab\tCtrl+T")),
            Box::new(item("new_window", "New window\tCtrl+N")),
            Box::new(item("new_incognito", "New incognito tab\tCtrl+Shift+N")),
            Box::new(item("reopen_tab", "Reopen closed tab\tCtrl+Shift+T")),
            Box::new(MenuItem::with_id(format!("{}:merge_windows", self.id), "Merge all windows", windows > 1, None)),
            Box::new(sep()),
            Box::new(item("history", "History\tCtrl+H")),
            Box::new(item("downloads", "Downloads\tCtrl+J")),
            Box::new(item("bookmarks", "Bookmarks\tCtrl+Shift+O")),
            Box::new(item("bookmark", "Bookmark this page\tCtrl+D")),
            Box::new(item("toggle_bookmarks_bar", if bar_shown { "Hide bookmarks bar\tCtrl+Shift+B" } else { "Show bookmarks bar\tCtrl+Shift+B" })),
            Box::new(sep()),
            Box::new(item("zoom_in", "Zoom in\tCtrl++")),
            Box::new(item("zoom_out", "Zoom out\tCtrl+-")),
            Box::new(item("zoom_reset", "Reset zoom\tCtrl+0")),
            Box::new(item("fullscreen", "Full screen\tF11")),
            Box::new(sep()),
            Box::new(CheckMenuItem::with_id(format!("{}:toggle_site_ads", self.id), "Block ads on this site", ads_apply, ads_apply && !ads_here, None)),
            Box::new(sep()),
            Box::new(item("find", "Find in page\tCtrl+F")),
            Box::new(item("print", "Print\tCtrl+P")),
            Box::new(item("devtools", "Developer tools\tF12")),
            Box::new(sep()),
            Box::new(item("clear_data", "Clear browsing data\tCtrl+Shift+Del")),
            Box::new(item("settings", "Settings")),
            Box::new(item("about", "About Feather")),
            Box::new(sep()),
            Box::new(item("quit", "Exit")),
        ];
        for i in &items {
            let _ = m.append(i.as_ref());
        }
        let pos = muda::dpi::Position::Logical(muda::dpi::LogicalPosition::new(x, y));
        unsafe {
            m.show_context_menu_for_hwnd(self.hwnd(), Some(pos));
        }
    }

    /// A tab's right-click menu. Its commands come back as Ev::Cmd("<window>:<command>:<tab>").
    fn show_tab_menu(&self, id: TabId, x: f64, y: f64) {
        use muda::{ContextMenu, MenuItem, PredefinedMenuItem, Submenu};
        let Some(tab) = self.index_of(id).map(|i| &self.tabs[i]) else { return };
        let many = self.tabs.len() > 1;
        let item = |cmd: &str, text: &str, enabled: bool| MenuItem::with_id(format!("{}:{cmd}:{id}", self.id), text, enabled, None);
        let items: Vec<Box<dyn muda::IsMenuItem>> = vec![
            Box::new(item("tab_window", "Move tab to new window", many)),
            Box::new(item("tab_mute", if tab.muted { "Unmute tab" } else { "Mute tab" }, true)),
            Box::new(PredefinedMenuItem::separator()),
            Box::new(item("tab_close", "Close tab", true)),
            Box::new(item("tab_close_others", "Close other tabs", many)),
        ];
        let m = Submenu::new("", true);
        for i in &items {
            let _ = m.append(i.as_ref());
        }
        let pos = muda::dpi::Position::Logical(muda::dpi::LogicalPosition::new(x, y));
        unsafe {
            m.show_context_menu_for_hwnd(self.hwnd(), Some(pos));
        }
    }
}

/// A tab carried by the pointer in a window of its own, after it was pulled out of a tab strip.
struct Drag {
    win: WinId,
    tab: TabId,
    /// Where it came from, so Esc can put it back.
    from: WinId,
    from_index: usize,
    /// Where the pointer holds the carried window, from its top-left corner (physical pixels).
    grab: (i32, i32),
    /// Where the pointer was last seen, so the window only moves when the pointer does.
    at: (i32, i32),
    /// The window whose toolbar the pointer is over, and where in it (toolbar pixels, rounded).
    over: Option<(WinId, i32)>,
}

/// A running download, and what its speed is worked out from.
struct Running {
    id: u64,
    tab: TabId,
    at: Instant,
    received: u64,
    speed: f64,
}

struct App {
    proxy: EventLoopProxy<Ev>,
    store: SharedStore,
    /// Windows, oldest first (they close before the engine context below).
    wins: Vec<Win>,
    _ctx: WebContext,
    env: ICoreWebView2Environment,
    /// The window last in front: menus without a window of their own, links from other apps and
    /// download notes go there.
    focused: WinId,
    next_id: TabId,
    next_win: WinId,
    closed: Vec<(String, String)>,
    compressed: bool,
    next_tick: Instant,
    last_external: Option<Instant>,
    last_save: Instant,
    ram: u64,
    drag: Option<Drag>,
    next_drag: Instant,
    running: Vec<Running>,
    /// Pages of closed tabs that are still downloading a file, kept out of sight and asleep until
    /// it is done: the engine goes on saving a file after its page closes, but stops saying how
    /// far it got and how it ended.
    parked: Vec<(TabId, WebView)>,
    next_progress: Instant,
    /// The last pop-up ad held back, and whose page asked for it (see UiMsg::OpenBlocked).
    blocked_popup: Option<(TabId, String)>,
    /// Empty windows given to pages whose pop-up ad was held back, and when (see `decoy`).
    decoys: Vec<(Instant, WebView)>,
    /// The download last opened, and when.
    last_opened: Option<(u64, Instant)>,
}

impl App {
    fn new(el: &Target, proxy: EventLoopProxy<Ev>, store: SharedStore) -> wry::Result<Self> {
        let mut ctx = WebContext::new(Some(Store::data_dir().join("engine")));
        let window = window_builder().build(el).expect("could not create the window");
        // The first toolbar starts the shared engine with Feather's switches; every later
        // toolbar and tab joins that engine.
        #[allow(unused_mut)]
        let mut args = engine::ENGINE_ARGS.to_string();
        // Debug builds can open a DevTools port for test recorders (never in a release build).
        #[cfg(debug_assertions)]
        if let Some(port) = std::env::var("FEATHER_DEVTOOLS_PORT").ok().and_then(|p| p.parse::<u16>().ok()) {
            args.push_str(&format!(" --remote-debugging-port={port}"));
        }
        #[cfg(debug_assertions)]
        if let Ok(rules) = std::env::var("FEATHER_HOST_RULES") {
            args.push_str(&format!(" --host-resolver-rules=\"{rules}\""));
        }
        let ui = build_toolbar(
            WebViewBuilder::new_with_web_context(&mut ctx).with_additional_browser_args(&args),
            &window,
            1,
            &proxy,
        )?;
        let env = ui.environment();
        Ok(Self {
            proxy,
            wins: vec![Win::new(1, window, ui, store.clone())],
            store,
            _ctx: ctx,
            env,
            focused: 1,
            next_id: 1,
            next_win: 2,
            closed: Vec::new(),
            compressed: false,
            next_tick: Instant::now() + TICK,
            last_external: None,
            last_save: Instant::now(),
            ram: 0,
            drag: None,
            next_drag: Instant::now(),
            running: Vec::new(),
            next_progress: Instant::now(),
            parked: Vec::new(),
            blocked_popup: None,
            decoys: Vec::new(),
            last_opened: None,
        })
    }

    // ---------- windows ----------

    fn win_index(&self, id: WinId) -> Option<usize> {
        self.wins.iter().position(|w| w.id == id)
    }

    /// The window last in front.
    fn front(&self) -> usize {
        self.win_index(self.focused).unwrap_or(self.wins.len().saturating_sub(1))
    }

    fn find_tab(&self, id: TabId) -> Option<(usize, usize)> {
        self.wins.iter().enumerate().find_map(|(wi, w)| w.index_of(id).map(|ti| (wi, ti)))
    }

    /// The window a tab is in, or the one in front if the tab is gone.
    fn window_of(&self, id: TabId) -> usize {
        self.find_tab(id).map_or_else(|| self.front(), |(wi, _)| wi)
    }

    fn push(&self, wi: usize) {
        self.wins[wi].push_state(self.ram);
    }

    /// Redraws every window's toolbar (after a change they all show, like bookmarks).
    // ---------- downloads ----------

    /// Sends the downloads to every window's toolbar, and to open Downloads pages.
    fn push_downloads(&self) {
        let on_page = |t: &&Tab| nav::internal_page(&t.url) == Some("downloads") && !t.suspended && t.webview.is_some();
        let (bar, page) = {
            let s = self.store.lock().unwrap();
            let recent: Vec<_> = s.downloads.iter().filter(|d| d.recent).take(50).map(|d| d.view()).collect();
            // The whole list, only for someone looking at it: it checks that each file still exists.
            let page = self.wins.iter().flat_map(|w| &w.tabs).any(|t| on_page(&t)).then(|| pages::downloads(&s));
            (json!(recent), page.unwrap_or_default())
        };
        for w in &self.wins {
            if !w.window.is_minimized() {
                let _ = w.ui.evaluate_script(&format!("window.feather&&feather.downloads({bar})"));
            }
            for t in w.tabs.iter().filter(on_page) {
                if let Some(wv) = &t.webview {
                    // The tab may have just moved on to a website, so the script looks where it
                    // is first: only Feather's own page ever gets the list. (A page can't fake its
                    // `location`, and can't read a script it is sent.)
                    let _ = wv.evaluate_script(&format!(
                        "if(location.origin==={}&&location.pathname==='/downloads'&&window.featherDownloads)featherDownloads({page})",
                        json!(nav::INTERNAL.trim_end_matches('/'))
                    ));
                }
            }
        }
    }

    /// Runs every PROGRESS_STEP while something downloads: how far each one is, and how fast.
    fn progress_step(&mut self) {
        self.next_progress = Instant::now() + PROGRESS_STEP;
        let mut lost = Vec::new();
        for r in &mut self.running {
            let (received, total) = match engine::download_now(r.id) {
                engine::DownloadNow::Running(received, total) => (received, total),
                engine::DownloadNow::Ended => continue, // its end is on the way (Ev::DownloadEnd)
                engine::DownloadNow::Gone => {
                    lost.push((r.id, r.received));
                    continue;
                }
            };
            let secs = r.at.elapsed().as_secs_f64().max(0.05);
            let latest = received.saturating_sub(r.received) as f64 / secs;
            // Smoothed, so the time left doesn't jump around.
            r.speed = if r.speed == 0.0 { latest } else { r.speed * 0.8 + latest * 0.2 };
            (r.at, r.received) = (Instant::now(), received);
            self.store.lock().unwrap().download_progress(r.id, received, total, r.speed as u64);
        }
        for (id, bytes) in lost {
            self.download_ended(id, "failed", bytes);
        }
        self.push_downloads();
    }

    fn download_ended(&mut self, id: u64, end: &str, bytes: u64) {
        engine::forget_download(id);
        let tab = self.running.iter().position(|r| r.id == id).map(|i| self.running.remove(i).tab);
        if let Some(t) = tab.filter(|t| !self.running.iter().any(|r| r.tab == *t)) {
            self.parked.retain(|(p, _)| *p != t); // its last download ended: the page can close
        }
        let Some(d) = self.store.lock().unwrap().finish_download(id, end, bytes) else { return };
        let name = d.file_name();
        let msg = match end {
            "done" => format!("Downloaded {name}"),
            "cancelled" => format!("Download cancelled: {name}"),
            _ => format!("Download failed: {name}"),
        };
        self.wins[tab.map_or_else(|| self.front(), |t| self.window_of(t))].download_toast(&msg);
        self.push_downloads();
    }

    /// Opens a downloaded file's folder. The toolbar and the Downloads page only name the
    /// download; the path comes from Feather's own list.
    /// Opens a finished download with the app Windows uses for it. The page or panel only names the
    /// download; which file that is comes from Feather's own list. Programs were asked about when
    /// they were saved, and Windows checks files from the web again as they open.
    fn open_download(&mut self, wi: usize, id: u64) {
        let Some(d) = self.store.lock().unwrap().download(id).filter(|d| d.state == "done").cloned() else { return };
        // The second click of a double click.
        if self.last_opened.is_some_and(|(o, at)| o == id && at.elapsed() < Duration::from_secs(1)) {
            return;
        }
        let path = PathBuf::from(&d.path);
        if !path.exists() {
            self.wins[wi].toast("That file was moved or deleted");
            self.push_downloads();
            return;
        }
        self.last_opened = Some((id, Instant::now()));
        let (p, win) = (self.proxy.clone(), self.wins[wi].id);
        engine::open_file(&path, move || {
            let _ = p.send_event(Ev::OpenFailed(win));
        });
    }

    /// Downloads a file that failed, was cancelled or is gone again, from the same address.
    fn retry_download(&self, wi: usize, id: u64) {
        let Some(url) = self.store.lock().unwrap().download(id).filter(|d| !d.active() && (d.state != "done" || d.gone())).map(|d| d.url.clone()) else { return };
        if !matches!(nav::scheme_of(&url).as_str(), "http" | "https") {
            self.wins[wi].toast("Start this download again from its page");
            return;
        }
        if let Some((tab, wv)) = self.wins[wi].active_tab().and_then(|t| Some((t, t.webview.as_ref()?))) {
            *tab.gate.asked.lock().unwrap() = url.clone();
            let _ = wv.load_url(&url);
        }
    }

    fn show_download(&self, wi: usize, id: u64) {
        let path = self.store.lock().unwrap().download(id).map(|d| PathBuf::from(&d.path));
        if let Some(p) = path {
            if p.exists() {
                engine::show_in_folder(&p);
            } else {
                self.wins[wi].toast("That file was moved or deleted");
                self.push_downloads();
            }
        }
    }

    fn push_all(&self) {
        for w in &self.wins {
            w.push_state(self.ram);
        }
    }

    /// Opens a hidden window without tabs and returns its index; the caller adds tabs and shows
    /// it. `place` gives its spot and size on screen (physical pixels), else Windows picks a spot.
    fn open_window(&mut self, el: &Target, place: Option<(PhysicalPosition<i32>, PhysicalSize<u32>)>) -> Option<usize> {
        let mut b = window_builder().with_visible(false);
        if let Some((pos, size)) = place {
            b = b.with_position(pos).with_inner_size(size);
        }
        let front = self.front();
        let window = match b.build(el) {
            Ok(w) => w,
            Err(e) => {
                self.wins[front].toast(&format!("Could not open a window: {e}"));
                return None;
            }
        };
        let id = self.next_win;
        self.next_win += 1;
        match build_toolbar(WebViewBuilder::new().with_environment(self.env.clone()), &window, id, &self.proxy) {
            Ok(ui) => {
                self.wins.push(Win::new(id, window, ui, self.store.clone()));
                Some(self.wins.len() - 1)
            }
            Err(e) => {
                self.wins[front].toast(&format!("Could not open a window: {e}"));
                None
            }
        }
    }

    fn show_window(&mut self, id: WinId) {
        let Some(wi) = self.win_index(id) else { return };
        let w = &self.wins[wi];
        w.layout();
        w.window.set_visible(true);
        w.window.set_focus();
        self.focused = id;
    }

    fn new_window(&mut self, el: &Target) {
        let Some(wi) = self.open_window(el, None) else { return };
        self.new_tab(wi, None, false, false, false);
        let id = self.wins[wi].id;
        self.show_window(id);
    }

    /// Closes a window with its tabs (Ctrl+Shift+T brings them back one by one). Closing the last
    /// window quits.
    fn close_window(&mut self, wi: usize, cf: &mut ControlFlow) {
        if self.wins.len() <= 1 {
            self.quit(cf);
            return;
        }
        for t in &self.wins[wi].tabs {
            remember(&mut self.closed, t);
        }
        self.remove_window(wi);
    }

    fn remove_window(&mut self, wi: usize) {
        self.decoys.clear(); // they may live in this window
        let mut w = self.wins.remove(wi);
        if self.drag.as_ref().is_some_and(|d| d.win == w.id) {
            self.drag = None;
        }
        for t in std::mem::take(&mut w.tabs) {
            self.let_go(t);
        }
        // Kept pages live in a window: move them to one that stays.
        if let Some(host) = self.wins.first().map(Win::hwnd) {
            for (_, wv) in &self.parked {
                let _ = wv.reparent(host);
            }
        }
        drop(w); // its pages, toolbar and window close here
        if self.win_index(self.focused).is_none() {
            self.focused = self.wins.last().map_or(0, |w| w.id);
        }
    }

    /// Moves a tab to another window with its page still running (it is not reloaded), so a
    /// call, a chat or a video carries on. A window left without tabs closes.
    fn move_tab(&mut self, from: WinId, id: TabId, to: WinId, index: usize, select: bool) {
        if from == to {
            return;
        }
        let (Some(a), Some(b)) = (self.win_index(from), self.win_index(to)) else { return };
        let Some(ti) = self.wins[a].index_of(id) else { return };
        let was_active = ti == self.wins[a].active;
        let mut tab = self.wins[a].tabs.remove(ti);
        // The window it leaves keeps showing one of its own tabs.
        let left = self.wins[a].tabs.len();
        if left > 0 {
            let w = &mut self.wins[a];
            if ti < w.active || w.active >= left {
                w.active = w.active.saturating_sub(1).min(left - 1);
            }
            if was_active {
                self.show_active(a, false);
            } else {
                self.push(a);
            }
        }
        let hwnd = self.wins[b].hwnd();
        tab.owner.store(hwnd, Ordering::Relaxed);
        if let Some(wv) = &tab.webview {
            let _ = wv.reparent(hwnd);
        }
        let w = &mut self.wins[b];
        let index = index.min(w.tabs.len());
        let first = w.tabs.is_empty();
        if !first && index <= w.active {
            w.active += 1;
        }
        if was_active && !(select || first) {
            tab.hidden_since = Some(Instant::now());
        }
        w.tabs.insert(index, tab);
        if select || first {
            self.switch_to(b, index, true);
        } else {
            w.tabs[index].hide();
            self.push(b);
        }
        if let Some(a) = self.win_index(from) {
            if self.wins[a].tabs.is_empty() {
                self.remove_window(a);
            }
        }
    }

    /// Moves a tab into a new window of its own, a little below and right of this one.
    fn tab_to_new_window(&mut self, el: &Target, wi: usize, id: TabId) {
        if self.wins[wi].tabs.len() < 2 {
            return;
        }
        let src = &self.wins[wi].window;
        let place = (!src.is_maximized() && src.fullscreen().is_none()).then(|| {
            let pos = src.outer_position().unwrap_or_default();
            let step = (32.0 * src.scale_factor()) as i32;
            (PhysicalPosition::new(pos.x + step, pos.y + step), src.inner_size())
        });
        let from = self.wins[wi].id;
        let Some(ni) = self.open_window(el, place) else { return };
        let to = self.wins[ni].id;
        self.move_tab(from, id, to, 0, true);
        self.show_window(to);
    }

    /// Moves every tab of the other windows into this one, after its own tabs and in their order.
    fn merge_windows(&mut self, wi: usize) {
        let to = self.wins[wi].id;
        let others: Vec<(WinId, Vec<TabId>, usize)> = self
            .wins
            .iter()
            .filter(|w| w.id != to)
            .map(|w| (w.id, w.tabs.iter().map(|t| t.id).collect(), w.active))
            .collect();
        for (from, ids, active) in others {
            let Some(base) = self.win_index(to).map(|i| self.wins[i].tabs.len()) else { return };
            // Each window's shown tab moves last, so the window it leaves never has to wake
            // another tab; the others leave room for it.
            for (j, id) in ids.iter().enumerate().filter(|&(j, _)| j != active) {
                self.move_tab(from, *id, to, base + j - usize::from(j > active), false);
            }
            if let Some(id) = ids.get(active) {
                self.move_tab(from, *id, to, base + active, false);
            }
        }
        if let Some(wi) = self.win_index(to) {
            self.wins[wi].window.set_focus();
            self.push(wi);
        }
    }

    // ---------- dragging a tab between windows ----------
    // The toolbar handles a drag inside its own tab strip. Once a tab is pulled out, it moves to a
    // new window that follows the pointer (Feather watches the pointer from here on, as the
    // button is still held): let go over another window's toolbar and the tab moves there, let
    // go anywhere else and it keeps its new window. Esc puts it back where it was.

    fn detach(&mut self, el: &Target, wi: usize, id: TabId, x: f64) {
        if self.drag.is_some() || self.wins[wi].tabs.len() < 2 {
            return;
        }
        let Some(ti) = self.wins[wi].index_of(id) else { return };
        let src = &self.wins[wi].window;
        let scale = src.scale_factor();
        let size: PhysicalSize<u32> = if src.is_maximized() || src.fullscreen().is_some() {
            LogicalSize::new(WINDOW_SIZE.0, WINDOW_SIZE.1).to_physical(scale)
        } else {
            src.inner_size()
        };
        // The pointer holds the new window in its address bar row, as far from the left edge as it
        // was in the old window, but clear of the window buttons and the far end.
        let margin = (120.0 * scale) as i32;
        let gx = ((x * scale) as i32).clamp(margin, (size.width as i32 - margin).max(margin));
        let grab = (gx, (DRAG_GRAB_Y * scale) as i32);
        let at = engine::cursor_pos();
        let from = self.wins[wi].id;
        let Some(ni) = self.open_window(el, Some((PhysicalPosition::new(at.0 - grab.0, at.1 - grab.1), size))) else { return };
        let to = self.wins[ni].id;
        self.move_tab(from, id, to, 0, true);
        self.show_window(to);
        if engine::left_button_down() {
            self.drag = Some(Drag { win: to, tab: id, from, from_index: ti, grab, at, over: None });
            self.next_drag = Instant::now();
        }
    }

    fn drag_step(&mut self) {
        self.next_drag = Instant::now() + DRAG_STEP;
        let Some(d) = self.drag.as_ref() else { return };
        let Some(di) = self.win_index(d.win) else {
            self.drag = None;
            return;
        };
        if engine::escape_down() {
            let d = self.drag.take().unwrap();
            self.clear_drop_hint(d.over);
            self.move_tab(d.win, d.tab, d.from, d.from_index, true);
            if let Some(fi) = self.win_index(d.from) {
                self.wins[fi].window.set_focus();
                self.focused = d.from;
            }
            return;
        }
        let at = engine::cursor_pos();
        let target = self.toolbar_under(at, d.win);
        let over = target.map(|(ti, x)| (self.wins[ti].id, x.round() as i32));
        if over != d.over {
            if over.map(|o| o.0) != d.over.map(|o| o.0) {
                self.clear_drop_hint(d.over);
            }
            if let Some((ti, x)) = target {
                self.wins[ti].drop_hint(Some(x));
            }
        }
        if engine::left_button_down() {
            let d = self.drag.as_mut().unwrap();
            d.over = over;
            if at != d.at {
                d.at = at;
                let pos = PhysicalPosition::new(at.0 - d.grab.0, at.1 - d.grab.1);
                self.wins[di].window.set_outer_position(pos);
            }
            return;
        }
        // Let go.
        let d = self.drag.take().unwrap();
        if let Some((ti, x)) = target {
            // The toolbar knows where its tabs are: it says where the tab goes, then Ev::Dropped
            // moves it.
            let (p, to) = (self.proxy.clone(), self.wins[ti].id);
            let (tab, from) = (d.tab, d.win);
            let _ = self.wins[ti].ui.evaluate_script_with_callback(&format!("window.feather?feather.dropIndex({x:.0}):-1"), move |r| {
                let index = r.trim().parse::<usize>().unwrap_or(usize::MAX);
                let _ = p.send_event(Ev::Dropped { tab, from, to, index });
            });
        }
    }

    fn clear_drop_hint(&self, over: Option<(WinId, i32)>) {
        if let Some(wi) = over.and_then(|(w, _)| self.win_index(w)) {
            self.wins[wi].drop_hint(None);
        }
    }

    /// The window (other than `skip`) whose toolbar is in front at a point on screen, and the
    /// point's distance from that window's left edge in toolbar pixels.
    fn toolbar_under(&self, pt: (i32, i32), skip: WinId) -> Option<(usize, f64)> {
        let skip_hwnd = self.win_index(skip).map_or(0, |i| self.wins[i].hwnd());
        let top = engine::window_at(pt, skip_hwnd)?;
        let wi = self.wins.iter().position(|w| w.hwnd() == top)?;
        self.wins[wi].toolbar_x(pt).map(|x| (wi, x))
    }

    // ---------- tabs ----------

    fn build_webview(&self, wi: usize, ti: usize, visible: bool, focused: bool) -> wry::Result<WebView> {
        let win = &self.wins[wi];
        let tab = &win.tabs[ti];
        let id = tab.id;
        let incognito = tab.incognito;
        let adopt = tab.adopt;
        let gate = tab.gate.clone();
        tab.owner.store(win.hwnd(), Ordering::Relaxed);
        let owner = tab.owner.clone();
        let url = if tab.url.is_empty() { nav::newtab() } else { tab.url.clone() };
        if nav::is_internal(&url) {
            *gate.expect_internal.lock().unwrap() = Some(url.clone());
        } else if nav::scheme_of(&url) == "file" {
            *gate.expect_file.lock().unwrap() = Some(url.clone());
        }
        let (smartscreen, tracking) = {
            let s = self.store.lock().unwrap();
            (s.settings.smartscreen, s.settings.tracking_prevention.clone())
        };
        let p = self.proxy.clone();
        let store = self.store.clone();
        let builder = WebViewBuilder::new()
            .with_environment(self.env.clone())
            .with_https_scheme(true)
            .with_incognito(incognito)
            .with_devtools(true)
            .with_hotkeys_zoom(true)
            .with_general_autofill_enabled(false)
            .with_bounds(win.content_rect())
            .with_visible(visible)
            .with_focused(focused);
        let wv = builder
            .with_initialization_script_for_main_only(engine::SMOOTH_VIDEO_JS, false)
            .with_initialization_script_for_main_only(engine::live_connections_js(), true)
            .with_custom_protocol("feather".into(), {
                let s = store.clone();
                move |_, req| pages::serve_internal(req, &s)
            })
            .with_ipc_handler({
                let p = p.clone();
                let gate = gate.clone();
                // Only Feather's own pages may send commands. Websites' messages are ignored, but
                // for the ad blocker's page script saying what a click landed on.
                move |req: Request<String>| {
                    if req.uri().to_string().starts_with(nav::INTERNAL) {
                        let _ = p.send_event(Ev::Page(id, req.into_body()));
                    } else {
                        gate.clicked(req.body());
                    }
                }
            })
            .with_document_title_changed_handler({
                let p = p.clone();
                move |t| {
                    let _ = p.send_event(Ev::Title(id, t));
                }
            })
            .with_on_page_load_handler({
                let p = p.clone();
                let gate = gate.clone();
                move |ev, url| match ev {
                    PageLoadEvent::Started => {
                        *gate.current.lock().unwrap() = url.clone();
                        let _ = p.send_event(Ev::LoadStarted(id, url));
                    }
                    PageLoadEvent::Finished => {
                        let _ = p.send_event(Ev::LoadFinished(id, url));
                    }
                }
            })
            .build_as_child(&win.window)?;

        engine::ignore_app_region(&wv);
        engine::answer_ads(&wv, &self.env, {
            let store = store.clone();
            let gate = gate.clone();
            move |url, document| {
                let next = gate.next.lock().unwrap();
                if document && *next == url {
                    return false; // the page itself, not a frame in it
                }
                let s = store.lock().unwrap();
                s.settings.block_ads
                    && [&*gate.current.lock().unwrap(), &*next].iter().all(|page| ads::is_ad(url, page) && !ads::allowed_on(page, s.ads_allowed()))
            }
        });
        engine::hear_frames(&wv, {
            let gate = gate.clone();
            move |msg| gate.clicked(&msg)
        });
        self.set_ad_blocker(&wv, &gate, false);
        engine::harden(&wv, smartscreen, &tracking);
        engine::attach_tab_hooks(
            &wv,
            engine::TabHooks {
                on_navigate: Box::new({
                    let p = p.clone();
                    let gate = gate.clone();
                    let store = store.clone();
                    move |req| {
                        let (https_first, allowed, takeover) = {
                            let s = store.lock().unwrap();
                            let page = gate.current.lock().unwrap();
                            // A page may not send this tab, or a window it opened, to a pop-up ad.
                            let by_page = !req.history_nav && *gate.asked.lock().unwrap() != req.url && (!req.user_initiated || gate.opened_by_page.load(Ordering::Relaxed));
                            let takeover = s.settings.block_ads && by_page && ads::is_takeover(&req.url, &page) && !ads::allowed_on(&page, s.ads_allowed());
                            (s.settings.https_first, s.http_allowed.clone(), takeover)
                        };
                        if takeover {
                            let _ = p.send_event(Ev::PopupBlocked(id, req.url, true));
                            if gate.opened_by_page.load(Ordering::Relaxed) {
                                let _ = p.send_event(Ev::CloseRequested(id));
                            }
                            return false;
                        }
                        let info = nav::NavInfo {
                            url: &req.url,
                            nav_id: req.nav_id,
                            history_nav: req.history_nav,
                            redirected: req.redirected,
                            user_initiated: req.user_initiated,
                        };
                        match nav::decide(&info, &gate, https_first, |h| allowed.contains(h)) {
                            nav::Decision::Allow => {
                                *gate.next.lock().unwrap() = req.url;
                                let _ = p.send_event(Ev::NavStart(id));
                                true
                            }
                            nav::Decision::Block => {
                                let _ = p.send_event(Ev::Blocked(id, req.url));
                                false
                            }
                            nav::Decision::Upgrade(u) => {
                                let _ = p.send_event(Ev::Load(id, u));
                                false
                            }
                            nav::Decision::Warn(u) => {
                                let _ = p.send_event(Ev::Insecure(id, u, false));
                                false
                            }
                            nav::Decision::External(u) => {
                                let _ = p.send_event(Ev::External(id, u));
                                false
                            }
                        }
                    }
                }),
                on_frame_navigate: Box::new({
                    let p = p.clone();
                    let gate = gate.clone();
                    move |url| {
                        let top = gate.current.lock().unwrap().clone();
                        let ok = nav::frame_allowed(&url, &top);
                        if !ok {
                            let _ = p.send_event(Ev::Blocked(id, url));
                        }
                        ok
                    }
                }),
                on_source: Box::new({
                    let p = p.clone();
                    move |url| {
                        let _ = p.send_event(Ev::Source(id, url));
                    }
                }),
                on_download: Box::new({
                    let p = p.clone();
                    let gate = gate.clone();
                    let store = store.clone();
                    move |r| {
                        let free_path = || safe_download_path(&r.suggested, |f| store.lock().unwrap().downloading_to(f));
                        let mut path = free_path()?;
                        // Programs, scripts and shortcuts can run code: ask before saving one.
                        if runs_code(&path) {
                            let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                            // The page asking for it; files a page makes itself (blob:, data:) have no host.
                            let page = gate.current.lock().unwrap().clone();
                            let site = nav::host_of(&page).or_else(|| nav::host_of(&r.url)).unwrap_or_else(|| "This page".into());
                            let text = format!(
                                "{site} wants to save this file to your Downloads folder:\n\n{name}\n\nFiles of this type can run programs and harm your computer. Only keep it if you trust the site and expected this download.\n\nSave it?"
                            );
                            if !engine::confirm(owner.load(Ordering::Relaxed), "Download a program?", &text) {
                                return None;
                            }
                            path = free_path()?; // another download may have taken the name meanwhile
                        }
                        let dl = store.lock().unwrap().add_download(&r.url, &path, incognito);
                        let _ = p.send_event(Ev::Download(id, dl));
                        Some((dl, path))
                    }
                }),
                on_download_end: Box::new({
                    let p = p.clone();
                    move |dl, end, bytes| {
                        let _ = p.send_event(Ev::DownloadEnd(dl, end, bytes));
                    }
                }),
                on_popup: Box::new({
                    let p = p.clone();
                    let store = store.clone();
                    let gate = gate.clone();
                    move |r| {
                        let (block, ad, clicked) = {
                            let s = store.lock().unwrap();
                            let page = gate.current.lock().unwrap();
                            let ad = s.settings.block_ads && !ads::allowed_on(&page, s.ads_allowed()) && ads::popup_is_ad(&r.url, &page, gate.click.lock().unwrap().as_ref());
                            (s.settings.block_popups, ad, r.user_initiated || ads::is_clicked_link(&r.url, gate.click.lock().unwrap().as_ref()))
                        };
                        if block && !clicked {
                            let _ = p.send_event(Ev::PopupBlocked(id, r.url, false));
                            return false;
                        }
                        if ad {
                            let _ = p.send_event(Ev::PopupBlocked(id, r.url, true));
                            let _ = p.send_event(Ev::Decoy(id, r.id));
                            return true;
                        }
                        if !nav::popup_allowed(&r.url) {
                            let _ = p.send_event(Ev::Blocked(id, r.url));
                            return false;
                        }
                        let _ = p.send_event(Ev::Popup {
                            from: id,
                            url: r.url,
                            background: r.background,
                            request: r.id,
                            script_window: r.script_window,
                        });
                        true
                    }
                }),
                on_close: Box::new({
                    let p = p.clone();
                    move || {
                        let _ = p.send_event(Ev::CloseRequested(id));
                    }
                }),
                on_nav_done: Box::new({
                    let p = p.clone();
                    let gate = gate.clone();
                    move |nav_id, status| {
                        // Only the https attempt Feather made itself can fall back to http, and only
                        // for failures that mean "no working https here" (see nav::fallback_reason).
                        let Some(cert) = status.and_then(nav::fallback_reason) else { return };
                        let mut up = gate.upgrade.lock().unwrap();
                        let ours = up.as_ref().is_some_and(|u| u.nav_id == Some(nav_id) && u.at.elapsed() < Duration::from_secs(60));
                        if ours {
                            if let Some(u) = up.take() {
                                let _ = p.send_event(Ev::Insecure(id, u.http_url, cert));
                            }
                        }
                    }
                }),
                on_shortcut: Box::new({
                    let p = p.clone();
                    move |cmd| {
                        let _ = p.send_event(Ev::TabCmd(id, cmd.to_string()));
                        true
                    }
                }),
                on_fullscreen: Box::new({
                    let p = p.clone();
                    move |on| {
                        let _ = p.send_event(Ev::PageFullscreen(id, on));
                    }
                }),
                on_audio: Box::new({
                    let p = p.clone();
                    move |on| {
                        let _ = p.send_event(Ev::Audio(id, on));
                    }
                }),
            },
        );
        if tab.muted {
            engine::set_muted(&wv, true);
        }
        // Loaded only now, so the ad blocker and the rules above are there for the first page too.
        // A pop-up's page comes from the engine: its webview must not load anything itself.
        if adopt.is_none() {
            *gate.asked.lock().unwrap() = url.clone();
            wv.load_url(&url)?;
        }
        Ok(wv)
    }

    /// Fits a tab with the ad blocker as Settings has it now, from its next page on. `again`: the
    /// tab had been fitted before.
    fn set_ad_blocker(&self, wv: &WebView, gate: &nav::TabGate, again: bool) {
        let (on, js) = {
            let s = self.store.lock().unwrap();
            let allowed: Vec<String> = s.ads_allowed().cloned().collect();
            (s.settings.block_ads, s.settings.block_ads.then(|| ads::page_script(engine::live_key(), &allowed)))
        };
        if again {
            engine::watch_requests(wv, false);
        }
        if on {
            engine::watch_requests(wv, true);
        }
        let old = gate.ad_script.lock().unwrap().take();
        let new = engine::swap_page_script(wv, old, js);
        *gate.ad_script.lock().unwrap() = new;
    }

    /// The ad blocker's settings changed: every open tab follows from its next page on.
    fn update_ad_blocker(&self) {
        for t in self.wins.iter().flat_map(|w| &w.tabs) {
            if let Some(wv) = &t.webview {
                self.set_ad_blocker(wv, &t.gate, true);
            }
        }
    }

    fn ensure_loaded(&mut self, wi: usize, idx: usize, visible: bool, focused: bool) {
        if idx >= self.wins[wi].tabs.len() || self.wins[wi].tabs[idx].webview.is_some() {
            return;
        }
        match self.build_webview(wi, idx, visible, focused) {
            Ok(wv) => {
                let t = &mut self.wins[wi].tabs[idx];
                t.webview = Some(wv);
                t.suspended = false;
            }
            Err(e) => self.wins[wi].toast(&format!("Could not open tab: {e}")),
        }
    }

    fn new_tab(&mut self, wi: usize, url: Option<String>, incognito: bool, background: bool, after_active: bool) {
        let id = self.next_id;
        self.next_id += 1;
        let tab = Tab::new(id, incognito, url.unwrap_or_else(nav::newtab), String::new());
        self.insert_tab(wi, tab, background, after_active);
    }

    /// Opens the tab a page asked for: a pop-up linked to its opener (a sign-in window) or a link
    /// opening in a new tab. It goes right after the opener, and its page is the one the engine
    /// hands over, so `window.open` returns it to the opener.
    fn open_popup(&mut self, from: TabId, url: String, background: bool, request: u64, script_window: bool) {
        let Some((wi, i)) = self.find_tab(from) else {
            engine::finish_popup(request, None);
            return;
        };
        if i != self.wins[wi].active {
            self.switch_to(wi, i, true);
        }
        let id = self.next_id;
        self.next_id += 1;
        let mut tab = Tab::new(id, self.wins[wi].tabs[i].incognito, url, String::new());
        tab.opener = Some((from, script_window.then(Instant::now)));
        tab.adopt = Some(request);
        tab.gate.opened_by_page.store(true, Ordering::Relaxed);
        self.insert_tab(wi, tab, background, true);
        let Some((wi, ti)) = self.find_tab(id) else {
            engine::finish_popup(request, None);
            return;
        };
        let t = &mut self.wins[wi].tabs[ti];
        t.adopt = None;
        engine::finish_popup(request, t.webview.as_ref());
        if t.webview.is_none() {
            let mut cf = ControlFlow::Wait;
            self.close_tab(wi, ti, &mut cf);
        }
    }

    /// Gives a page whose pop-up ad was held back a real window, empty, silent and never shown.
    /// Pages ask `window.open` whether their ad opened; this one looks as if it did, and as if you
    /// closed it a few seconds later. One at a time, so a page can't pile them up.
    fn decoy(&mut self, from: TabId, request: u64) {
        let wv = match self.find_tab(from) {
            Some((wi, i)) if self.decoys.is_empty() => {
                let win = &self.wins[wi];
                WebViewBuilder::new()
                    .with_environment(self.env.clone())
                    .with_incognito(win.tabs[i].incognito)
                    .with_visible(false)
                    .with_focused(false)
                    .with_bounds(win.content_rect())
                    .build_as_child(&win.window)
                    .ok()
            }
            _ => None,
        };
        if let Some(wv) = &wv {
            engine::keep_empty(wv, &self.env);
        }
        engine::finish_popup(request, wv.as_ref());
        self.decoys.extend(wv.map(|wv| (Instant::now(), wv)));
    }

    /// A page closed its own tab (`window.close()`): a sign-in pop-up that is done goes back to
    /// the page that opened it.
    fn close_requested(&mut self, id: TabId, cf: &mut ControlFlow) {
        let Some((wi, ti)) = self.find_tab(id) else { return };
        let opener = self.wins[wi].tabs[ti].opener.map(|(o, _)| o);
        let was_active = ti == self.wins[wi].active;
        self.close_tab(wi, ti, cf);
        if was_active {
            if let Some((owi, oti)) = opener.and_then(|o| self.find_tab(o)) {
                if owi == wi || !self.wins[owi].window.is_minimized() {
                    self.switch_to(owi, oti, true);
                }
            }
        }
    }

    fn insert_tab(&mut self, wi: usize, tab: Tab, background: bool, after_active: bool) {
        let w = &mut self.wins[wi];
        let idx = if after_active && !w.tabs.is_empty() { (w.active + 1).min(w.tabs.len()) } else { w.tabs.len() };
        w.tabs.insert(idx, tab);
        if !background || w.tabs.len() == 1 {
            if idx <= w.active && w.tabs.len() > 1 {
                w.active += 1; // keep pointing at the same tab before switching
            }
            self.switch_to(wi, idx, true);
        } else {
            if idx <= w.active {
                w.active += 1;
            }
            self.ensure_loaded(wi, idx, false, false);
            self.wins[wi].layout();
            self.push(wi);
        }
    }

    /// Hides the window's current tab (it will fall asleep later) and shows another one.
    fn switch_to(&mut self, wi: usize, idx: usize, focus: bool) {
        let w = &mut self.wins[wi];
        if idx >= w.tabs.len() {
            return;
        }
        if idx != w.active {
            let active = w.active;
            if let Some(old) = w.tabs.get_mut(active) {
                old.hidden_since = Some(Instant::now());
                old.hide();
            }
        }
        w.active = idx;
        self.show_active(wi, focus);
    }

    /// Shows the window's active tab, loading or waking it if needed. `focus` also gives it the
    /// keyboard, which brings the window to the front: not wanted for a window in the background.
    fn show_active(&mut self, wi: usize, focus: bool) {
        let idx = self.wins[wi].active;
        if idx >= self.wins[wi].tabs.len() {
            return;
        }
        self.wins[wi].dropdown = 0.0;
        self.wins[wi].tabs[idx].hidden_since = None;
        if self.wins[wi].tabs[idx].webview.is_none() {
            self.ensure_loaded(wi, idx, true, focus);
        } else {
            let t = &self.wins[wi].tabs[idx];
            if let Some(wv) = &t.webview {
                let _ = wv.set_memory_usage_level(MemoryUsageLevel::Normal);
                if t.suspended {
                    engine::resume(wv);
                }
                engine::notify_moved(wv);
            }
        }
        let w = &mut self.wins[wi];
        w.tabs[idx].suspended = false;
        w.tabs[idx].low_mem = false;
        w.layout();
        if focus {
            if nav::internal_page(&w.tabs[idx].url) == Some("newtab") {
                w.focus_address();
            } else if let Some(wv) = &w.tabs[idx].webview {
                let _ = wv.focus();
            }
        }
        self.push(wi);
    }

    fn close_tab(&mut self, wi: usize, idx: usize, cf: &mut ControlFlow) {
        if idx >= self.wins[wi].tabs.len() {
            return;
        }
        let tab = self.wins[wi].tabs.remove(idx);
        remember(&mut self.closed, &tab);
        self.let_go(tab); // frees the tab's page and its memory
        let w = &mut self.wins[wi];
        if w.tabs.is_empty() {
            self.close_window(wi, cf);
            return;
        }
        if idx < w.active || w.active >= w.tabs.len() {
            w.active = w.active.saturating_sub(1).min(w.tabs.len() - 1);
        }
        self.show_active(wi, true);
    }

    /// Closes a tab's page, or keeps it out of sight and asleep while it still downloads a file
    /// (see `parked`).
    fn let_go(&mut self, mut tab: Tab) {
        if !self.running.iter().any(|r| r.tab == tab.id) {
            return;
        }
        if let Some(wv) = tab.webview.take() {
            let _ = wv.set_visible(false);
            engine::set_muted(&wv, true);
            engine::try_suspend(&wv);
            self.parked.push((tab.id, wv));
        }
    }

    fn toggle_mute(&mut self, wi: usize, idx: usize) {
        let Some(t) = self.wins[wi].tabs.get_mut(idx) else { return };
        t.muted = !t.muted;
        if let Some(wv) = &t.webview {
            engine::set_muted(wv, t.muted);
        }
        self.push(wi);
    }

    /// Loads a URL the browser (not a web page) chose: address bar, bookmark, menu.
    fn load_in(&mut self, wi: usize, idx: usize, url: &str) {
        let active = self.wins[wi].active;
        let Some(tab) = self.wins[wi].tabs.get_mut(idx) else { return };
        if nav::is_internal(url) {
            *tab.gate.expect_internal.lock().unwrap() = Some(url.to_string());
        } else if nav::scheme_of(url) == "file" {
            *tab.gate.expect_file.lock().unwrap() = Some(url.to_string());
        }
        tab.url = url.to_string();
        tab.title.clear();
        match &tab.webview {
            Some(wv) => {
                *tab.gate.asked.lock().unwrap() = url.to_string();
                let _ = wv.load_url(url);
            }
            None => self.ensure_loaded(wi, idx, idx == active, idx == active),
        }
        self.push(wi);
    }

    fn open_page(&mut self, wi: usize, page: &str) {
        let url = nav::internal(page);
        // Reuse a tab of this window already showing this page, else open a new one.
        if let Some(i) = self.wins[wi].tabs.iter().position(|t| t.url == url && !t.incognito) {
            self.switch_to(wi, i, true);
            return;
        }
        let current_is_newtab = self.wins[wi].active_tab().is_some_and(|t| nav::internal_page(&t.url) == Some("newtab") && !t.incognito);
        if current_is_newtab {
            let a = self.wins[wi].active;
            self.load_in(wi, a, &url);
        } else {
            self.new_tab(wi, Some(url), false, false, true);
        }
    }

    // ---------- commands ----------

    fn run(&mut self, wi: usize, cmd: &str, el: &Target, cf: &mut ControlFlow) {
        // Commands for one tab, from its right-click menu: "<command>:<tab id>".
        if let Some((op, arg)) = cmd.split_once(':') {
            let Ok(id) = arg.parse::<TabId>() else { return };
            let Some(ti) = self.wins[wi].index_of(id) else { return };
            match op {
                "tab_window" => self.tab_to_new_window(el, wi, id),
                "tab_mute" => self.toggle_mute(wi, ti),
                "tab_close" => self.close_tab(wi, ti, cf),
                "tab_close_others" => {
                    let w = &mut self.wins[wi];
                    let keep = w.tabs.remove(ti);
                    let others = std::mem::replace(&mut w.tabs, vec![keep]);
                    w.active = 0;
                    for t in others {
                        remember(&mut self.closed, &t);
                        self.let_go(t);
                    }
                    self.show_active(wi, true);
                }
                _ => {}
            }
            return;
        }
        let w = &self.wins[wi];
        let len = w.tabs.len();
        match cmd {
            "new_tab" => self.new_tab(wi, None, false, false, false),
            "new_window" => self.new_window(el),
            "new_incognito" => self.new_tab(wi, None, true, false, false),
            "close_tab" => self.close_tab(wi, w.active, cf),
            "close_window" => self.close_window(wi, cf),
            "merge_windows" => self.merge_windows(wi),
            "reopen_tab" => {
                if let Some((url, _)) = self.closed.pop() {
                    self.new_tab(wi, Some(url), false, false, false);
                }
            }
            "next_tab" => self.switch_to(wi, (w.active + 1) % len, true),
            "prev_tab" => self.switch_to(wi, (w.active + len - 1) % len, true),
            "tab_last" => self.switch_to(wi, len - 1, true),
            c if c.starts_with("tab_") => {
                if let Ok(n) = c[4..].parse::<usize>() {
                    if n >= 1 && n <= len {
                        self.switch_to(wi, n - 1, true);
                    }
                }
            }
            "focus_address" => w.focus_address(),
            "focus_page" => {
                if let Some(wv) = w.active_wv() {
                    let _ = wv.focus();
                }
            }
            "bookmark" => {
                let Some(t) = w.active_tab() else { return };
                if !web_or_file(&t.url) {
                    return;
                }
                let (url, title) = (t.url.clone(), t.display_title());
                let added = self.store.lock().unwrap().toggle_bookmark(&url, &title);
                self.push_all();
                self.wins[wi].toast(if added { "Bookmarked" } else { "Bookmark removed" });
            }
            "history" | "downloads" | "bookmarks" | "settings" | "about" => self.open_page(wi, cmd),
            "home" => self.load_in(wi, w.active, &nav::newtab()),
            "back" => {
                if let Some(wv) = w.active_wv() {
                    let _ = wv.go_back();
                }
            }
            "forward" => {
                if let Some(wv) = w.active_wv() {
                    let _ = wv.go_forward();
                }
            }
            "reload" => {
                if let Some(wv) = w.active_wv() {
                    let _ = wv.reload();
                }
            }
            "stop" => {
                if let Some(wv) = w.active_wv() {
                    engine::stop(wv);
                }
            }
            "zoom_in" | "zoom_out" | "zoom_reset" => {
                let Some(wv) = w.active_wv() else { return };
                let z = engine::zoom_factor(wv);
                let next = match cmd {
                    "zoom_in" => ZOOM_STEPS.iter().copied().find(|s| *s > z + 0.001).unwrap_or(5.0),
                    "zoom_out" => ZOOM_STEPS.iter().rev().copied().find(|s| *s < z - 0.001).unwrap_or(0.25),
                    _ => 1.0,
                };
                engine::set_zoom(wv, next);
                w.toast(&format!("Zoom {}%", (next * 100.0).round()));
            }
            "find" => {
                if let Some(wv) = w.active_wv() {
                    let _ = wv.focus();
                    if !engine::find(wv, w.hwnd()) {
                        w.toast("Click the page, then press Ctrl+F");
                    }
                }
            }
            "print" => {
                if let Some(wv) = w.active_wv() {
                    let _ = wv.print();
                }
            }
            "devtools" => {
                if let Some(wv) = w.active_wv() {
                    wv.open_devtools();
                }
            }
            "fullscreen" => {
                let w = &mut self.wins[wi];
                w.fullscreen = !w.fullscreen;
                w.apply_fullscreen();
                if w.fullscreen {
                    w.fullscreen_notice("Full screen. Press F11 to exit.");
                } else if w.notice_until.is_some() {
                    w.end_notice();
                }
            }
            "toggle_bookmarks_bar" => {
                {
                    let mut s = self.store.lock().unwrap();
                    s.settings.show_bookmarks_bar = !s.settings.show_bookmarks_bar;
                    s.save_settings();
                }
                for w in &self.wins {
                    w.layout();
                }
                self.push_all();
            }
            "toggle_site_ads" => {
                let Some((site, private)) = w.active_tab().and_then(|t| Some((ads::site_key(&t.url)?, t.incognito))) else { return };
                let allow = {
                    let mut s = self.store.lock().unwrap();
                    let allow = !s.ads_allowed().any(|a| *a == site);
                    s.allow_ads(&site, allow, private);
                    allow
                };
                self.update_ad_blocker();
                let w = &self.wins[wi];
                w.toast(&if allow { format!("Ads allowed on {site}") } else { format!("Ads blocked on {site}") });
                if let Some(wv) = w.active_wv() {
                    let _ = wv.reload();
                }
            }
            "clear_data" => self.clear_data(wi),
            "quit" => self.quit(cf),
            _ => {}
        }
    }

    fn clear_data(&mut self, wi: usize) {
        let ok = engine::confirm(
            self.wins[wi].hwnd(),
            "Clear browsing data",
            "Delete your history, download list, cookies, cache and saved site data?\n\nYou will be signed out of websites. Bookmarks and settings are kept.",
        );
        if !ok {
            return;
        }
        engine::clear_browsing_data(&self.wins[wi].ui);
        {
            let mut s = self.store.lock().unwrap();
            s.clear_history();
            s.clear_downloads();
            s.http_allowed.clear();
            s.ads_allowed_private.clear();
        }
        self.closed.clear();
        self.push_downloads();
        self.wins[wi].toast("Browsing data cleared");
    }

    fn quit(&mut self, cf: &mut ControlFlow) {
        self.save_session();
        self.store.lock().unwrap().flush_history();
        self.drag = None;
        self.decoys.clear();
        self.wins.clear();
        *cf = ControlFlow::Exit;
    }

    /// Saves every window's tabs (not incognito ones), so the next start can bring them back.
    fn save_session(&self) {
        let mut windows = Vec::new();
        for w in &self.wins {
            let mut tabs = Vec::new();
            let mut active = 0;
            for (i, t) in w.tabs.iter().enumerate() {
                if t.incognito || t.url.is_empty() || t.url.len() > store::MAX_URL || nav::internal_page(&t.url) == Some("insecure") {
                    continue;
                }
                if i == w.active {
                    active = tabs.len();
                }
                tabs.push(SessionTab { url: t.url.clone(), title: t.title.clone() });
            }
            if !tabs.is_empty() {
                windows.push(SessionWindow { tabs, active });
            }
        }
        let mut windows = windows.into_iter();
        let first = windows.next().unwrap_or_default();
        let session = store::Session { tabs: first.tabs, active: first.active, more_windows: windows.collect() };
        self.store.lock().unwrap().save_session(&session);
    }

    // ---------- events ----------

    fn handle(&mut self, ev: Ev, el: &Target, cf: &mut ControlFlow) {
        #[cfg(debug_assertions)]
        eprintln!("[ev] {ev:?}");
        match ev {
            Ev::Ui(wid, body) => {
                let Some(wi) = self.win_index(wid) else { return };
                if let Ok(msg) = serde_json::from_str::<UiMsg>(&body) {
                    self.on_ui(wi, msg, el, cf);
                }
            }
            Ev::Page(id, body) => {
                if let Ok(msg) = serde_json::from_str::<PageMsg>(&body) {
                    self.on_page(id, msg);
                }
            }
            Ev::Title(id, title) => {
                let Some((wi, i)) = self.find_tab(id) else { return };
                let t = &mut self.wins[wi].tabs[i];
                t.title = store::clip(&title, 300);
                if !t.incognito && matches!(nav::scheme_of(&t.url).as_str(), "http" | "https") && !nav::is_internal(&t.url) {
                    let (url, title) = (t.url.clone(), t.title.clone());
                    self.store.lock().unwrap().update_title(&url, &title);
                }
                self.push(wi);
            }
            Ev::NavStart(id) => {
                let Some((wi, i)) = self.find_tab(id) else { return };
                self.wins[wi].tabs[i].loading = true;
                self.push(wi);
            }
            Ev::LoadStarted(id, url) => {
                let Some((wi, i)) = self.find_tab(id) else { return };
                let t = &mut self.wins[wi].tabs[i];
                if t.url != url {
                    t.title.clear();
                }
                t.url = url;
                t.loading = true;
                self.push(wi);
            }
            Ev::Source(id, url) => {
                let Some((wi, i)) = self.find_tab(id) else { return };
                let t = &mut self.wins[wi].tabs[i];
                // Same-page changes (history.pushState, #fragments) on a loaded page. While a
                // navigation runs, LoadStarted and LoadFinished set the address instead.
                if t.url != url && !url.is_empty() && !t.loading {
                    t.url = url;
                    self.push(wi);
                }
            }
            Ev::LoadFinished(id, url) => {
                let Some((wi, i)) = self.find_tab(id) else { return };
                let t = &mut self.wins[wi].tabs[i];
                t.loading = false;
                t.url = url.clone();
                if !t.incognito && matches!(nav::scheme_of(&url).as_str(), "http" | "https") && !nav::is_internal(&url) {
                    let title = t.title.clone();
                    self.store.lock().unwrap().record_visit(&url, &title);
                }
                self.push(wi);
            }
            Ev::Load(id, url) => {
                if let Some((wi, i)) = self.find_tab(id) {
                    let tab = &self.wins[wi].tabs[i];
                    if let Some(wv) = &tab.webview {
                        // Still your doing if you typed the address this was made from.
                        let mut asked = tab.gate.asked.lock().unwrap();
                        if asked.split_once("://").map(|a| a.1) == url.split_once("://").map(|u| u.1) {
                            *asked = url.clone();
                        }
                        drop(asked);
                        let _ = wv.load_url(&url);
                    }
                }
            }
            Ev::Insecure(id, http_url, cert) => {
                if let Some((wi, i)) = self.find_tab(id) {
                    let why = if cert { "&why=cert" } else { "" };
                    let url = format!("{}?url={}{why}", nav::internal("insecure"), nav::encode_query(&http_url));
                    self.load_in(wi, i, &url);
                }
            }
            Ev::External(id, url) => {
                // One question at a time, and not again right after one was answered.
                if self.last_external.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
                    return;
                }
                let Some((wi, i)) = self.find_tab(id) else { return };
                let site = nav::host_of(&self.wins[wi].tabs[i].url).unwrap_or_else(|| "This page".into());
                let app = if nav::scheme_of(&url) == "tel" { "your phone app" } else { "your email app" };
                let text = format!("{site} wants to open {app} with this link:\n\n{}\n\nOpen it?", nav::escape_external(&url));
                self.last_external = Some(Instant::now());
                if engine::confirm(self.wins[wi].hwnd(), "Open another app?", &text) {
                    engine::open_external(&url);
                }
                self.last_external = Some(Instant::now());
            }
            Ev::Popup { from, url, background, request, script_window } => self.open_popup(from, url, background, request, script_window),
            Ev::CloseRequested(id) => self.close_requested(id, cf),
            Ev::Quit => self.quit(cf),
            Ev::Decoy(from, request) => self.decoy(from, request),
            Ev::PopupBlocked(id, url, ad) => {
                let w = &self.wins[self.window_of(id)];
                let msg = if ad { "Pop-up ad blocked" } else { "Pop-up blocked" };
                if web_or_file(&url) && nav::scheme_of(&url) != "file" {
                    w.toast_with(msg, "Open", "open_blocked");
                    self.blocked_popup = Some((id, url));
                } else {
                    w.toast(msg);
                    self.blocked_popup = None;
                }
            }
            Ev::Blocked(id, url) => {
                let scheme = nav::scheme_of(&url);
                let msg = match scheme.as_str() {
                    "https" => "Blocked a website from opening a Feather page".to_string(),
                    "file" => "Blocked a website from opening a file on your computer".to_string(),
                    "javascript" | "data" => format!("Blocked an unsafe {scheme}: link"),
                    s if !s.is_empty() => format!("Blocked a link that tried to open an app ({s}:)"),
                    _ => "Blocked an unsafe link".to_string(),
                };
                self.wins[self.window_of(id)].toast(&msg);
            }
            Ev::Download(tab, id) => {
                let Some(name) = self.store.lock().unwrap().download(id).map(|d| d.file_name()) else { return };
                let now = Instant::now();
                if self.running.is_empty() {
                    self.next_progress = now + PROGRESS_STEP;
                }
                self.running.push(Running { id, tab, at: now, received: 0, speed: 0.0 });
                self.wins[self.window_of(tab)].download_toast(&format!("Downloading {name}"));
                self.push_downloads();
            }
            Ev::OpenFailed(win) => {
                let wi = self.win_index(win).unwrap_or_else(|| self.front());
                self.wins[wi].toast("No app on this computer opens that file. Use Show in folder instead");
            }
            Ev::DownloadEnd(id, end, bytes) => self.download_ended(id, end, bytes),
            Ev::Cmd(s) => {
                // "<window id>:<command>"; a window closed meanwhile hands it to the one in front.
                let (wid, cmd) = s.split_once(':').unwrap_or(("", s.as_str()));
                let wi = wid.parse::<WinId>().ok().and_then(|w| self.win_index(w)).unwrap_or_else(|| self.front());
                self.run(wi, cmd, el, cf);
            }
            Ev::TabCmd(id, cmd) => {
                if let Some((wi, _)) = self.find_tab(id) {
                    self.run(wi, &cmd, el, cf);
                }
            }
            Ev::Foreground => {
                for w in &self.wins {
                    w.push_frame();
                }
            }
            Ev::Open(links) => {
                let wi = self.front();
                self.open_links(wi, links);
            }
            Ev::PageFullscreen(id, on) => {
                let Some((wi, i)) = self.find_tab(id) else { return };
                let w = &mut self.wins[wi];
                if i == w.active || !on {
                    w.page_fullscreen = on;
                    w.apply_fullscreen();
                    if on {
                        let site = nav::host_of(&w.tabs[i].url).unwrap_or_else(|| "This page".into());
                        w.fullscreen_notice(&format!("{site} is now full screen. Press Esc to exit."));
                    } else if w.notice_until.is_some() {
                        w.end_notice();
                    }
                }
            }
            Ev::Audio(id, on) => {
                if let Some((wi, i)) = self.find_tab(id) {
                    let t = &mut self.wins[wi].tabs[i];
                    t.audio = on;
                    // Also when the sound stops: the tab counts as playing for a moment longer.
                    t.audio_seen = Some(Instant::now());
                    // Sound came back in a background tab: its full memory budget, so it never stutters.
                    if on && t.low_mem {
                        if let Some(wv) = &t.webview {
                            let _ = wv.set_memory_usage_level(MemoryUsageLevel::Normal);
                        }
                        t.low_mem = false;
                    }
                    self.push(wi);
                }
            }
            Ev::Live(id, live) => {
                let Some((wi, i)) = self.find_tab(id) else { return };
                let settings = self.store.lock().unwrap().settings.clone();
                let active = i == self.wins[wi].active;
                let t = &mut self.wins[wi].tabs[i];
                t.live_asked = None;
                #[cfg(debug_assertions)]
                eprintln!("[live] tab {id}: {}", if live { "busy (live connection or playing), stays awake" } else { "not busy" });
                if live {
                    t.live_seen = Some(Instant::now());
                    return;
                }
                // Things may have changed while the page answered. A tab that was busy a moment
                // ago keeps its grace time (rest_due checks it).
                if active || t.playing() {
                    return;
                }
                if let Some(r) = rest_due(t, &settings) {
                    rest(t, r);
                    self.push(wi);
                }
            }
            Ev::Dropped { tab, from, to, index } => {
                self.move_tab(from, tab, to, index, true);
                if let Some(wi) = self.win_index(to) {
                    self.wins[wi].window.set_focus();
                    self.focused = to;
                }
            }
        }
    }

    fn on_window(&mut self, wi: usize, event: WindowEvent<'_>, cf: &mut ControlFlow) {
        match event {
            WindowEvent::CloseRequested => self.close_window(wi, cf),
            WindowEvent::Resized(size) => {
                let w = &self.wins[wi];
                if size.width == 0 || size.height == 0 || w.window.is_minimized() {
                    self.on_minimized(wi);
                } else {
                    w.layout();
                    w.push_frame();
                }
            }
            WindowEvent::Moved(_) => self.wins[wi].notify_moved(),
            WindowEvent::ScaleFactorChanged { .. } => self.wins[wi].layout(),
            // Wait a moment so a click that brought the window forward lands first.
            WindowEvent::Focused(focused) => {
                #[cfg(debug_assertions)]
                eprintln!("[focus] window {} focused={focused}", self.wins[wi].id);
                let w = &mut self.wins[wi];
                w.push_frame();
                if focused {
                    self.focused = w.id;
                }
                // Back from Alt+Tab, the taskbar or a dialog: hand the keyboard to the page right
                // away, or the first keys typed land on the bare window and are lost. When a click
                // brought the window forward, wait and let the click put the focus where it landed.
                if focused && !engine::mouse_button_down() {
                    w.refocus_at = None;
                    w.restore_focus();
                } else {
                    w.refocus_at = focused.then(|| Instant::now() + Duration::from_millis(200));
                }
            }
            _ => {}
        }
    }

    fn on_ui(&mut self, wi: usize, msg: UiMsg, el: &Target, cf: &mut ControlFlow) {
        match msg {
            UiMsg::Ready => {
                let w = &self.wins[wi];
                w.push_state(self.ram);
                w.push_frame();
                self.push_downloads();
                let w = &self.wins[wi];
                if w.active_tab().is_some_and(|t| nav::internal_page(&t.url) == Some("newtab")) {
                    w.focus_address();
                }
            }
            UiMsg::Navigate { text } => {
                let (engine_name, safe) = self.search_prefs();
                if let Some(url) = nav::resolve_input(&text, &engine_name, &safe) {
                    let a = self.wins[wi].active;
                    self.load_in(wi, a, &url);
                    if let Some(wv) = self.wins[wi].active_wv() {
                        let _ = wv.focus();
                    }
                }
            }
            UiMsg::Select { id } => {
                if let Some(i) = self.wins[wi].index_of(id) {
                    self.switch_to(wi, i, true);
                }
            }
            UiMsg::Close { id } => {
                if let Some(i) = self.wins[wi].index_of(id) {
                    self.close_tab(wi, i, cf);
                }
            }
            UiMsg::Mute { id } => {
                if let Some(i) = self.wins[wi].index_of(id) {
                    self.toggle_mute(wi, i);
                }
            }
            UiMsg::Run { name } => self.run(wi, &name, el, cf),
            UiMsg::Menu { x, y } => self.wins[wi].show_menu(x, y, self.wins.len()),
            UiMsg::TabMenu { id, x, y } => self.wins[wi].show_tab_menu(id, x, y),
            UiMsg::MoveTab { id, index } => {
                let w = &mut self.wins[wi];
                if let Some(from) = w.index_of(id) {
                    let active = w.active_tab().map(|t| t.id);
                    let tab = w.tabs.remove(from);
                    let to = index.min(w.tabs.len());
                    w.tabs.insert(to, tab);
                    w.active = active.and_then(|a| w.index_of(a)).unwrap_or(0);
                }
                self.push(wi);
            }
            UiMsg::Detach { id, x } if x.is_finite() => self.detach(el, wi, id, x),
            UiMsg::Detach { .. } => {}
            UiMsg::Suggest { text } => {
                let list: Vec<serde_json::Value> = self
                    .store
                    .lock()
                    .unwrap()
                    .suggest(&text, 6)
                    .into_iter()
                    .map(|(title, url, kind)| json!({"title": title, "url": url, "kind": kind}))
                    .collect();
                let _ = self.wins[wi].ui.evaluate_script(&format!("window.feather&&feather.suggest({},{})", json!(text), json!(list)));
            }
            UiMsg::Dropdown { height } => {
                let w = &mut self.wins[wi];
                w.dropdown = if height.is_finite() { height.clamp(0.0, 420.0) } else { 0.0 };
                if w.dropdown > 0.0 {
                    engine::raise(&w.ui);
                }
                w.layout();
            }
            UiMsg::DownloadOpen { id } => self.open_download(wi, id),
            UiMsg::DownloadRetry { id } => self.retry_download(wi, id),
            UiMsg::DownloadsLook => self.push_downloads(),
            UiMsg::DownloadShow { id } => self.show_download(wi, id),
            UiMsg::DownloadCancel { id } => engine::cancel_download(id),
            UiMsg::OpenBlocked => {
                if let Some((from, url)) = self.blocked_popup.take() {
                    let incognito = match self.find_tab(from) {
                        Some((w, t)) => self.wins[w].tabs[t].incognito,
                        // Its tab is gone: open it where nothing is kept if that is where you are.
                        None => self.wins[wi].active_tab().is_some_and(|t| t.incognito),
                    };
                    self.new_tab(wi, Some(url), incognito, false, true);
                }
            }
            UiMsg::Open { url, new_tab } => self.open_from_user(wi, url, new_tab),
            UiMsg::Window { action, dir } => {
                let w = &self.wins[wi];
                match action.as_str() {
                    "close" => self.close_window(wi, cf),
                    "minimize" => w.window.set_minimized(true),
                    "zoom" => w.window.set_maximized(!w.window.is_maximized()),
                    // Pressed and dragged on empty toolbar space: the toolbar is the title bar.
                    "move" => engine::grab(w.hwnd(), engine::Grab::Move),
                    "menu" => engine::window_menu(w.hwnd()),
                    // The toolbar covers the window's top edge, so it passes on drags that start there.
                    "resize" if !w.window.is_maximized() => {
                        let edge = match dir.as_str() {
                            "nw" => engine::Grab::TopLeft,
                            "ne" => engine::Grab::TopRight,
                            _ => engine::Grab::Top,
                        };
                        engine::grab(w.hwnd(), edge);
                    }
                    _ => {}
                }
            }
        }
    }

    /// Bookmarks, history and suggestions: only web (or local file) addresses are accepted.
    fn open_from_user(&mut self, wi: usize, url: String, new_tab: bool) {
        if !web_or_file(&url) || nav::host_of(&url).is_none() && nav::scheme_of(&url) != "file" {
            return;
        }
        if new_tab {
            let incognito = self.wins[wi].active_tab().is_some_and(|t| t.incognito);
            self.new_tab(wi, Some(url), incognito, true, true);
        } else {
            let a = self.wins[wi].active;
            self.load_in(wi, a, &url);
            if let Some(wv) = self.wins[wi].active_wv() {
                let _ = wv.focus();
            }
        }
    }

    fn on_page(&mut self, id: TabId, msg: PageMsg) {
        let Some((wi, i)) = self.find_tab(id) else { return };
        // Check again which internal page is showing: each page may only do its own job.
        let page = nav::internal_page(&self.wins[wi].tabs[i].url).unwrap_or("").to_string();
        if page.is_empty() {
            return;
        }
        match (page.as_str(), msg) {
            ("newtab", PageMsg::Navigate { text }) => {
                let (engine_name, safe) = self.search_prefs();
                if let Some(url) = nav::resolve_input(&text, &engine_name, &safe) {
                    self.load_in(wi, i, &url);
                }
            }
            (_, PageMsg::Open { url, new_tab }) => self.open_from_user(wi, url, new_tab),
            (_, PageMsg::OpenPage { page: p }) => {
                if ["history", "bookmarks", "downloads", "settings", "about"].contains(&p.as_str()) {
                    self.load_in(wi, i, &nav::internal(&p));
                }
            }
            ("history", PageMsg::HistoryRemove { url }) => self.store.lock().unwrap().remove_history(&url),
            ("history", PageMsg::HistoryClear) => self.store.lock().unwrap().clear_history(),
            ("bookmarks", PageMsg::BookmarkRemove { url }) | ("newtab", PageMsg::BookmarkRemove { url }) => {
                self.store.lock().unwrap().remove_bookmark(&url);
                self.push_all();
            }
            ("downloads", PageMsg::DownloadOpen { id }) => self.open_download(wi, id),
            ("downloads", PageMsg::DownloadRetry { id }) => self.retry_download(wi, id),
            ("downloads", PageMsg::DownloadShow { id }) => self.show_download(wi, id),
            ("downloads", PageMsg::DownloadCancel { id }) => engine::cancel_download(id),
            ("downloads", PageMsg::DownloadsClear) => {
                self.store.lock().unwrap().clear_downloads();
                self.push_downloads();
            }
            ("settings", PageMsg::Set { key, value }) => self.apply_setting(&key, &value),
            ("settings", PageMsg::ClearData) => self.clear_data(wi),
            ("insecure", PageMsg::AllowHttp { url }) => {
                if nav::scheme_of(&url) == "http" {
                    if let Some(host) = nav::host_of(&url) {
                        self.store.lock().unwrap().http_allowed.insert(host);
                        self.load_in(wi, i, &url);
                    }
                }
            }
            ("insecure", PageMsg::GoBack) => {
                let can_back = self.wins[wi].tabs[i].webview.as_ref().is_some_and(|w| w.can_go_back().unwrap_or(false));
                if can_back {
                    if let Some(wv) = &self.wins[wi].tabs[i].webview {
                        let _ = wv.go_back();
                    }
                } else {
                    self.load_in(wi, i, &nav::newtab());
                }
            }
            _ => {}
        }
    }

    /// The search engine and SafeSearch choice from Settings, for searches typed by the user.
    fn search_prefs(&self) -> (String, String) {
        let s = &self.store.lock().unwrap().settings;
        (s.search_engine.clone(), s.safe_search.clone())
    }

    fn apply_setting(&mut self, key: &str, value: &serde_json::Value) {
        let mut s = self.store.lock().unwrap();
        let st = &mut s.settings;
        let as_bool = value.as_bool();
        let as_str = value.as_str().unwrap_or("");
        match key {
            "search_engine" if ["duckduckgo", "google", "bing", "brave", "startpage"].contains(&as_str) => st.search_engine = as_str.into(),
            "safe_search" if ["engine", "off", "moderate", "strict"].contains(&as_str) => st.safe_search = as_str.into(),
            "tracking_prevention" if ["off", "basic", "balanced", "strict"].contains(&as_str) => st.tracking_prevention = as_str.into(),
            "unload_after_min" => match value.as_u64() {
                Some(m @ (0 | 5 | 10 | 30 | 60)) => st.unload_after_min = m as u32,
                _ => return,
            },
            "restore_session" if as_bool.is_some() => st.restore_session = as_bool.unwrap(),
            "show_bookmarks_bar" if as_bool.is_some() => st.show_bookmarks_bar = as_bool.unwrap(),
            "https_first" if as_bool.is_some() => st.https_first = as_bool.unwrap(),
            "smartscreen" if as_bool.is_some() => st.smartscreen = as_bool.unwrap(),
            "block_popups" if as_bool.is_some() => st.block_popups = as_bool.unwrap(),
            "block_ads" if as_bool.is_some() => st.block_ads = as_bool.unwrap(),
            // Settings' list of sites where ads are allowed: block them there again.
            "block_ads_on" if !as_str.is_empty() => s.allow_ads(as_str, false, false),
            "suspend_background" if as_bool.is_some() => st.suspend_background = as_bool.unwrap(),
            "compress_on_minimize" if as_bool.is_some() => st.compress_on_minimize = as_bool.unwrap(),
            _ => return,
        }
        s.save_settings();
        let settings = s.settings.clone();
        drop(s);
        if key.starts_with("block_ads") {
            self.update_ad_blocker();
        }
        for w in &self.wins {
            for t in &w.tabs {
                if let Some(wv) = &t.webview {
                    engine::set_tracking_prevention(wv, &settings.tracking_prevention);
                    engine::set_smartscreen(wv, settings.smartscreen);
                }
            }
            engine::set_tracking_prevention(&w.ui, &settings.tracking_prevention);
            w.layout();
        }
        self.push_all();
    }

    // ---------- memory saver ----------
    // A background tab goes to sleep after SLEEP_AFTER and is unloaded after the time set in
    // Settings, unless it is playing sound or holds a live connection (see live_connections.js).

    fn tick(&mut self) {
        self.next_tick = Instant::now() + TICK;
        self.decoys.retain(|(at, _)| at.elapsed() < DECOY_LIFE);
        let settings = self.store.lock().unwrap().settings.clone();
        let mut changed = vec![false; self.wins.len()];
        let waiting_for_popup: std::collections::HashSet<TabId> = self
            .wins
            .iter()
            .flat_map(|w| &w.tabs)
            .filter_map(|t| match t.opener {
                Some((o, Some(at))) if at.elapsed() < POPUP_WAIT => Some(o),
                _ => None,
            })
            .collect();
        // A download belongs to the tab it started in, and stops with it.
        let downloading: std::collections::HashSet<TabId> = self.running.iter().map(|r| r.tab).collect();

        for (wi, w) in self.wins.iter_mut().enumerate() {
            let shown = w.active;
            for (i, t) in w.tabs.iter_mut().enumerate() {
                if i == shown {
                    continue;
                }
                let Some(wv) = t.webview.as_ref() else { continue };
                // Never put a tab that is playing sound to sleep, nor lower its memory: music and
                // video keep playing smoothly in the background.
                if t.audio || engine::is_playing_audio(wv) {
                    t.audio_seen = Some(Instant::now());
                    if t.low_mem {
                        let _ = wv.set_memory_usage_level(MemoryUsageLevel::Normal);
                        t.low_mem = false;
                    }
                    continue;
                }
                // Silent for a moment only: the gap between two videos or songs, an ad, buffering.
                if t.audio_seen.is_some_and(|at| at.elapsed() < BUSY_GRACE) {
                    continue;
                }
                if !t.low_mem {
                    let _ = wv.set_memory_usage_level(MemoryUsageLevel::Low);
                    t.low_mem = true;
                }
                if waiting_for_popup.contains(&t.id) || downloading.contains(&t.id) {
                    continue;
                }
                let due = rest_due(t, &settings);
                // Already asleep, so nothing live can be cut off.
                if matches!(due, Some(Rest::Unload)) && t.suspended {
                    rest(t, Rest::Unload);
                    changed[wi] = true;
                    continue;
                }
                // Ask the page before it rests: a tab holding a live connection (chat, a call, a
                // live feed) or playing media stays awake, or its server would drop it or the music
                // would stop. A tab that was busy lately is asked again every LIVE_RECHECK, so a
                // short break (a chat reconnecting) is seen as one. The answer arrives as Ev::Live.
                let busy_lately = t.live_seen.is_some_and(|at| at.elapsed() < BUSY_GRACE);
                let waiting = t.live_asked.is_some_and(|at| at.elapsed() < LIVE_ANSWER_WAIT);
                let asked_lately = t.asked_at.is_some_and(|at| at.elapsed() < LIVE_RECHECK);
                if (due.is_some() || busy_lately) && !waiting && !asked_lately {
                    t.live_asked = Some(Instant::now());
                    t.asked_at = t.live_asked;
                    let (p, id) = (self.proxy.clone(), t.id);
                    engine::ask_live(wv, move |live| {
                        let _ = p.send_event(Ev::Live(id, live));
                    });
                }
            }
        }

        // Minimized windows: the engine is shared, so its memory is only compressed once every
        // window is minimized (and nothing is playing).
        let now = Instant::now();
        let mut all_minimized = true;
        for (wi, w) in self.wins.iter_mut().enumerate() {
            if w.window.is_minimized() {
                w.minimized_since.get_or_insert(now);
            } else {
                all_minimized = false;
                if w.minimized_since.take().is_some() {
                    let _ = w.ui.set_memory_usage_level(MemoryUsageLevel::Normal);
                    let shown = w.active;
                    if let Some(t) = w.tabs.get_mut(shown) {
                        if let Some(wv) = &t.webview {
                            let _ = wv.set_memory_usage_level(MemoryUsageLevel::Normal);
                        }
                        t.low_mem = false;
                    }
                    changed[wi] = true;
                }
            }
        }
        if all_minimized {
            let since = self.wins.iter().filter_map(|w| w.minimized_since).max().unwrap_or(now);
            // Flushing memory while music or video plays would page it straight back in: skip it then.
            let playing = self.wins.iter().flat_map(|w| &w.tabs).any(Tab::playing);
            if settings.compress_on_minimize && !self.compressed && !playing && since.elapsed() > Duration::from_secs(2) {
                engine::compress_memory(&engine::engine_pids(&self.wins[0].ui));
                self.compressed = true;
            }
        } else {
            self.compressed = false;
            let ram = engine::memory_bytes(&engine::engine_pids(&self.wins[0].ui));
            if ram / (1 << 20) != self.ram / (1 << 20) {
                self.ram = ram;
                changed.iter_mut().for_each(|c| *c = true);
            }
        }

        if self.last_save.elapsed() > Duration::from_secs(30) {
            self.last_save = Instant::now();
            self.store.lock().unwrap().flush_history();
            self.save_session();
        }
        for (wi, c) in changed.into_iter().enumerate() {
            if c && !self.wins[wi].window.is_minimized() {
                self.push(wi);
            }
        }
    }

    fn on_minimized(&mut self, wi: usize) {
        let w = &mut self.wins[wi];
        if w.minimized_since.is_none() {
            w.minimized_since = Some(Instant::now());
            for t in &mut w.tabs {
                if let Some(wv) = &t.webview {
                    if !t.playing() {
                        let _ = wv.set_memory_usage_level(MemoryUsageLevel::Low);
                        t.low_mem = true;
                    }
                }
            }
            let _ = w.ui.set_memory_usage_level(MemoryUsageLevel::Low);
        }
    }

    fn restore_tabs(&mut self, el: &Target) {
        let (restore, session) = {
            let s = self.store.lock().unwrap();
            (s.settings.restore_session, s.load_session())
        };
        if let Some(session) = session.filter(|s| restore && !s.tabs.is_empty()) {
            self.restore_window(0, &session.tabs, session.active);
            for sw in session.more_windows.iter().take(20) {
                let Some(wi) = self.open_window(el, None) else { break };
                self.restore_window(wi, &sw.tabs, sw.active);
                if self.wins[wi].tabs.is_empty() {
                    self.remove_window(wi);
                } else {
                    let w = &self.wins[wi];
                    w.layout();
                    w.window.set_visible(true);
                }
            }
        }
        // A link passed on the command line (e.g. when set as default browser) opens in a new tab.
        self.open_links(0, instance::launch_links());
        if self.wins[0].tabs.is_empty() {
            self.new_tab(0, None, false, false, false);
        }
        self.focused = self.wins[0].id;
        self.wins[0].window.set_focus();
    }

    /// Restored tabs stay unloaded (no memory used) until you click them; only each window's
    /// shown tab loads.
    fn restore_window(&mut self, wi: usize, tabs: &[SessionTab], active: usize) {
        for st in tabs.iter().take(100) {
            if !web_or_file(&st.url) && !nav::is_internal(&st.url) {
                continue;
            }
            let id = self.next_id;
            self.next_id += 1;
            self.wins[wi].tabs.push(Tab::new(id, false, st.url.clone(), st.title.clone()));
        }
        let len = self.wins[wi].tabs.len();
        if len > 0 {
            self.wins[wi].active = active.min(len - 1);
            self.show_active(wi, true);
        }
    }

    /// Opens each link in a new tab, checked like text typed into the address bar, then brings the
    /// window forward. Used for the links Feather starts with and for those another copy hands over.
    fn open_links(&mut self, wi: usize, links: Vec<String>) {
        let (engine_name, safe) = self.search_prefs();
        for link in links {
            if link.len() > store::MAX_URL {
                continue;
            }
            if let Some(url) = nav::resolve_input(&link, &engine_name, &safe) {
                self.new_tab(wi, Some(url), false, false, false);
            }
        }
        let w = &self.wins[wi];
        if w.window.is_minimized() {
            w.window.set_minimized(false);
        }
        w.window.set_focus();
    }
}

fn logical_size(window: &Window) -> (f64, f64) {
    let s = window.inner_size().to_logical::<f64>(window.scale_factor());
    (s.width, s.height)
}

/// What the memory saver does with a background tab.
enum Rest {
    /// Its scripts and timers stop; it wakes when you look at it.
    Sleep,
    /// It is closed completely; it reloads when you click it.
    Unload,
}

/// What the memory saver should do with a background tab now, if anything. A tab is idle from
/// when it was hidden, or from when it last played sound or was busy, whichever is later; and a
/// tab busy less than BUSY_GRACE ago isn't idle yet.
fn rest_due(t: &Tab, s: &store::Settings) -> Option<Rest> {
    let hidden = t.hidden_since?.elapsed();
    let quiet = [t.audio_seen, t.live_seen].into_iter().flatten().map(|at| at.elapsed()).min();
    if quiet.is_some_and(|q| q < BUSY_GRACE) {
        return None;
    }
    let idle = quiet.map_or(hidden, |q| q.min(hidden));
    if t.webview.is_none() {
        None
    } else if s.unload_after_min > 0 && idle > Duration::from_secs(s.unload_after_min as u64 * 60) {
        Some(Rest::Unload)
    } else if s.suspend_background && !t.suspended && idle > SLEEP_AFTER {
        Some(Rest::Sleep)
    } else {
        None
    }
}

fn rest(t: &mut Tab, r: Rest) {
    match r {
        Rest::Unload => {
            #[cfg(debug_assertions)]
            eprintln!("[tick] unloading tab {}", t.id);
            t.webview = None; // fully unloaded; reloads when you click the tab
            t.suspended = false;
        }
        Rest::Sleep => {
            #[cfg(debug_assertions)]
            eprintln!("[tick] suspending tab {}", t.id);
            if let Some(wv) = &t.webview {
                engine::try_suspend(wv);
            }
            t.suspended = true;
        }
    }
}

fn main() {
    // Already running? Hand it the link and stop here.
    if !instance::claim(&instance::launch_links()) {
        return;
    }
    if wry::webview_version().is_err() {
        let _ = engine::confirm(
            0,
            "Feather",
            "Feather needs the Microsoft Edge WebView2 Runtime, which is missing on this PC.\n\nInstall it from Microsoft's website (search for \"WebView2 Runtime\") and start Feather again.",
        );
        return;
    }
    let store: SharedStore = Arc::new(Mutex::new(Store::load()));
    let event_loop = EventLoopBuilder::<Ev>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    {
        let p = Mutex::new(proxy.clone());
        muda::MenuEvent::set_event_handler(Some(Arc::new(move |e: muda::MenuEvent| {
            let _ = p.lock().unwrap().send_event(Ev::Cmd(e.id.0.clone()));
        })));
        let p = Mutex::new(proxy.clone());
        engine::on_foreground_change(move || {
            let _ = p.lock().unwrap().send_event(Ev::Foreground);
        });
        let p = Mutex::new(proxy.clone());
        let q = Mutex::new(proxy.clone());
        instance::listen(
            move |links| {
                let _ = p.lock().unwrap().send_event(Ev::Open(links));
            },
            move || {
                let _ = q.lock().unwrap().send_event(Ev::Quit);
            },
        );
    }

    let mut app = match App::new(&event_loop, proxy, store) {
        Ok(app) => app,
        Err(e) => {
            let _ = engine::confirm(0, "Feather", &format!("Feather could not start the web engine:\n\n{e}"));
            return;
        }
    };
    app.restore_tabs(&event_loop);

    event_loop.run(move |event, el, control_flow| {
        if app.wins.is_empty() {
            return; // quitting
        }
        if app.drag.is_some() && Instant::now() >= app.next_drag {
            app.drag_step();
        }
        if !app.running.is_empty() && Instant::now() >= app.next_progress {
            app.progress_step();
        }
        match event {
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                let now = Instant::now();
                for w in &mut app.wins {
                    if w.refocus_at.is_some_and(|t| now >= t) {
                        w.refocus_at = None;
                        w.restore_focus();
                    }
                    if w.notice_until.is_some_and(|t| now >= t) {
                        w.end_notice();
                    }
                }
                if now >= app.next_tick {
                    app.tick();
                }
            }
            Event::WindowEvent { window_id, event, .. } => {
                if let Some(wi) = app.wins.iter().position(|w| w.window.id() == window_id) {
                    app.on_window(wi, event, control_flow);
                }
            }
            Event::UserEvent(ev) => app.handle(ev, el, control_flow),
            _ => {}
        }
        if !app.wins.is_empty() && *control_flow != ControlFlow::Exit {
            let mut wake = app.next_tick;
            for w in &app.wins {
                for t in [w.refocus_at, w.notice_until].into_iter().flatten() {
                    wake = wake.min(t);
                }
            }
            if app.drag.is_some() {
                wake = wake.min(app.next_drag);
            }
            if !app.running.is_empty() {
                wake = wake.min(app.next_progress);
            }
            *control_flow = ControlFlow::WaitUntil(wake);
        }
    });
}
