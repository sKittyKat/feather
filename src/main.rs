//! Feather: a tiny, private, low-memory web browser.
//!
//! The window, tabs and toolbar are Rust; pages are rendered by WebView2, the Chromium engine
//! built into Windows and kept up to date by Microsoft. All tabs share one engine instance.

// A Windows app, never a console program: no black console window opens with it, in any build.
// (Debug logging still works when stderr is redirected to a file.)
#![cfg_attr(not(test), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("Feather runs on Windows: it uses the WebView2 (Chromium) engine.");

mod engine;
mod instance;
mod nav;
mod pages;
mod store;

use serde::Deserialize;
use serde_json::json;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use store::{SessionTab, SharedStore, Store};
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows, WindowExtWindows};
use tao::window::{Fullscreen, Icon, ResizeDirection, Window, WindowBuilder};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment;
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::http::Request;
use wry::{MemoryUsageLevel, PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

type TabId = u64;

const TICK: Duration = Duration::from_secs(3);
// Toolbar rows; they must match ui/toolbar.css.
const NAV_BAR: f64 = 44.0;
const BOOKMARKS_BAR: f64 = 28.0;
const TAB_STRIP: f64 = 34.0;
const NOTICE_W: f64 = 540.0;
const NOTICE_H: f64 = 46.0;
const SLEEP_AFTER: Duration = Duration::from_secs(20);
/// A background tab with a live connection is asked again this often; it sleeps once it has none.
const LIVE_RECHECK: Duration = Duration::from_secs(15);
/// A tab that hasn't answered within this time is asked again.
const LIVE_ANSWER_WAIT: Duration = Duration::from_secs(10);
const ZOOM_STEPS: &[f64] = &[0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0];

#[derive(Debug)]
enum Ev {
    Ui(String),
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
    Popup { from: TabId, url: String, background: bool },
    PopupBlocked,
    Blocked(String),
    Download(String, PathBuf, bool),
    DownloadDone(String, Option<PathBuf>, bool),
    Cmd(String),
    PageFullscreen(TabId, bool),
    Audio(TabId, bool),
    /// A background tab's answer: does its page hold a live connection?
    Live(TabId, bool),
    /// Some window came to the front: refresh the window buttons' active look.
    Foreground,
    /// Links handed over by another copy of Feather (see instance.rs).
    Open(Vec<String>),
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
    Suggest { text: String },
    Dropdown { height: f64 },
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
    DownloadShow { index: usize },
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
    hidden_since: Option<Instant>,
    suspended: bool,
    /// Running at the engine's low memory target (hidden and silent).
    low_mem: bool,
    /// Feather asked the page whether it holds a live connection, and is waiting for the answer.
    live_asked: Option<Instant>,
    /// When the page last said it holds a live connection (chat, a call, a live feed).
    live_seen: Option<Instant>,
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
            hidden_since: Some(Instant::now()),
            suspended: false,
            low_mem: false,
            live_asked: None,
            live_seen: None,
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
}

struct App {
    window: Window,
    proxy: EventLoopProxy<Ev>,
    store: SharedStore,
    ui: WebView,
    _ctx: WebContext,
    env: ICoreWebView2Environment,
    tabs: Vec<Tab>,
    active: usize,
    next_id: TabId,
    closed: Vec<(String, String)>,
    dropdown: f64,
    fullscreen: bool,
    page_fullscreen: bool,
    minimized_since: Option<Instant>,
    compressed: bool,
    next_tick: Instant,
    refocus_at: Option<Instant>,
    /// While set, a "press Esc to exit full screen" notice shows over the page.
    notice_until: Option<Instant>,
    last_external: Option<Instant>,
    last_save: Instant,
    ram: u64,
    /// Toolbar height the views were last laid out for.
    last_top: Cell<f64>,
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { position: LogicalPosition::new(x, y).into(), size: LogicalSize::new(w.max(0.0), h.max(0.0)).into() }
}

/// Cleans a download's file name and keeps it inside the user's Downloads folder.
fn safe_download_path(suggested: &Path) -> Option<PathBuf> {
    let dir = dirs::download_dir()?;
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
    while candidate.exists() && n < 1000 {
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

impl App {
    fn new(window: Window, proxy: EventLoopProxy<Ev>, store: SharedStore) -> wry::Result<Self> {
        let mut ctx = WebContext::new(Some(Store::data_dir().join("engine")));
        let (w, _) = logical_size(&window);
        let p = proxy.clone();
        // The toolbar is created first: it starts the shared engine with Feather's switches.
        let ui = WebViewBuilder::new_with_web_context(&mut ctx)
            .with_additional_browser_args(engine::ENGINE_ARGS)
            .with_https_scheme(true)
            .with_browser_accelerator_keys(false)
            .with_default_context_menus(false)
            .with_hotkeys_zoom(false)
            .with_devtools(false)
            .with_bounds(rect(0.0, 0.0, w, NAV_BAR))
            .with_custom_protocol("feather".into(), |_, req| pages::serve_ui(req))
            .with_ipc_handler(move |req: Request<String>| {
                if req.uri().to_string().starts_with(nav::UI) {
                    let _ = p.send_event(Ev::Ui(req.into_body()));
                }
            })
            .with_url(nav::UI)
            .build_as_child(&window)?;
        engine::harden(&ui, false, "strict");
        engine::enable_drag_regions(&ui);
        engine::lock_ui_navigation(&ui);
        let env = ui.environment();
        Ok(Self {
            window,
            proxy,
            store,
            ui,
            _ctx: ctx,
            env,
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
            closed: Vec::new(),
            dropdown: 0.0,
            fullscreen: false,
            page_fullscreen: false,
            minimized_since: None,
            compressed: false,
            next_tick: Instant::now() + TICK,
            refocus_at: None,
            notice_until: None,
            last_external: None,
            last_save: Instant::now(),
            ram: 0,
            last_top: Cell::new(-1.0),
        })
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

    // ---------- tabs ----------

    fn index_of(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    fn build_webview(&self, tab: &Tab, visible: bool) -> wry::Result<WebView> {
        let id = tab.id;
        let incognito = tab.incognito;
        let gate = tab.gate.clone();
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
        let wv = WebViewBuilder::new()
            .with_environment(self.env.clone())
            .with_https_scheme(true)
            .with_incognito(incognito)
            .with_devtools(true)
            .with_hotkeys_zoom(true)
            .with_general_autofill_enabled(false)
            .with_bounds(self.content_rect())
            .with_visible(visible)
            .with_focused(visible)
            .with_url(&url)
            .with_initialization_script_for_main_only(engine::SMOOTH_VIDEO_JS, false)
            .with_initialization_script_for_main_only(engine::live_connections_js(), true)
            .with_custom_protocol("feather".into(), {
                let s = store.clone();
                move |_, req| pages::serve_internal(req, &s)
            })
            .with_ipc_handler({
                let p = p.clone();
                // Only Feather's own pages may send commands; messages from websites are ignored.
                move |req: Request<String>| {
                    if req.uri().to_string().starts_with(nav::INTERNAL) {
                        let _ = p.send_event(Ev::Page(id, req.into_body()));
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
            .with_download_started_handler({
                let p = p.clone();
                let gate = gate.clone();
                let owner = self.window.hwnd();
                move |url, path: &mut PathBuf| {
                    let Some(safe) = safe_download_path(path) else { return false };
                    // Programs, scripts and shortcuts can run code: ask before saving one.
                    if runs_code(&safe) {
                        let name = safe.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                        // The page asking for it; files a page makes itself (blob:, data:) have no host.
                        let page = gate.current.lock().unwrap().clone();
                        let site = nav::host_of(&page).or_else(|| nav::host_of(&url)).unwrap_or_else(|| "This page".into());
                        let text = format!(
                            "{site} wants to save this file to your Downloads folder:\n\n{name}\n\nFiles of this type can run programs and harm your computer. Only keep it if you trust the site and expected this download.\n\nSave it?"
                        );
                        if !engine::confirm(owner, "Download a program?", &text) {
                            return false;
                        }
                    }
                    *path = safe.clone();
                    let _ = p.send_event(Ev::Download(url, safe, incognito));
                    true
                }
            })
            .with_download_completed_handler({
                let p = p.clone();
                move |url, path, ok| {
                    let _ = p.send_event(Ev::DownloadDone(url, path, ok));
                }
            })
            .build_as_child(&self.window)?;

        engine::harden(&wv, smartscreen, &tracking);
        engine::attach_tab_hooks(
            &wv,
            engine::TabHooks {
                on_navigate: Box::new({
                    let p = p.clone();
                    let gate = gate.clone();
                    let store = store.clone();
                    move |req| {
                        let (https_first, allowed) = {
                            let s = store.lock().unwrap();
                            (s.settings.https_first, s.http_allowed.clone())
                        };
                        let info = nav::NavInfo {
                            url: &req.url,
                            nav_id: req.nav_id,
                            history_nav: req.history_nav,
                            redirected: req.redirected,
                            user_initiated: req.user_initiated,
                        };
                        match nav::decide(&info, &gate, https_first, |h| allowed.contains(h)) {
                            nav::Decision::Allow => {
                                let _ = p.send_event(Ev::NavStart(id));
                                true
                            }
                            nav::Decision::Block => {
                                let _ = p.send_event(Ev::Blocked(req.url));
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
                            let _ = p.send_event(Ev::Blocked(url));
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
                on_popup: Box::new({
                    let p = p.clone();
                    let store = store.clone();
                    move |r| {
                        let block = store.lock().unwrap().settings.block_popups;
                        if block && !r.user_initiated {
                            let _ = p.send_event(Ev::PopupBlocked);
                        } else {
                            let _ = p.send_event(Ev::Popup { from: id, url: r.url, background: r.background });
                        }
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
                        let _ = p.send_event(Ev::Cmd(cmd.to_string()));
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
        Ok(wv)
    }

    fn ensure_loaded(&mut self, idx: usize, visible: bool) {
        if idx >= self.tabs.len() || self.tabs[idx].webview.is_some() {
            return;
        }
        match self.build_webview(&self.tabs[idx], visible) {
            Ok(wv) => {
                let t = &mut self.tabs[idx];
                t.webview = Some(wv);
                t.suspended = false;
            }
            Err(e) => self.toast(&format!("Could not open tab: {e}")),
        }
    }

    fn new_tab(&mut self, url: Option<String>, incognito: bool, background: bool, after_active: bool) {
        let id = self.next_id;
        self.next_id += 1;
        let tab = Tab::new(id, incognito, url.unwrap_or_else(nav::newtab), String::new());
        let idx = if after_active && !self.tabs.is_empty() { (self.active + 1).min(self.tabs.len()) } else { self.tabs.len() };
        self.tabs.insert(idx, tab);
        if !background || self.tabs.len() == 1 {
            if idx <= self.active && self.tabs.len() > 1 {
                self.active += 1; // keep pointing at the same tab before switching
            }
            self.switch_to(idx);
        } else {
            if idx <= self.active {
                self.active += 1;
            }
            self.ensure_loaded(idx, false);
            self.layout();
            self.push_state();
        }
    }

    /// Hides the current tab (it will fall asleep later) and shows another one.
    fn switch_to(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        if idx != self.active {
            if let Some(old) = self.tabs.get_mut(self.active) {
                old.hidden_since = Some(Instant::now());
                if let Some(wv) = &old.webview {
                    engine::set_shown(wv, false);
                    // A tab playing music or video keeps its full memory budget so playback never
                    // stutters; the memory saver lowers it once the sound stops.
                    if !(old.audio || engine::is_playing_audio(wv)) {
                        let _ = wv.set_memory_usage_level(MemoryUsageLevel::Low);
                        old.low_mem = true;
                    }
                }
            }
        }
        self.active = idx;
        self.show_active();
    }

    fn show_active(&mut self) {
        let idx = self.active;
        if idx >= self.tabs.len() {
            return;
        }
        self.dropdown = 0.0;
        self.tabs[idx].hidden_since = None;
        if self.tabs[idx].webview.is_none() {
            self.ensure_loaded(idx, true);
        } else if let Some(wv) = &self.tabs[idx].webview {
            let _ = wv.set_memory_usage_level(MemoryUsageLevel::Normal);
            if self.tabs[idx].suspended {
                engine::resume(wv);
            }
        }
        self.tabs[idx].suspended = false;
        self.tabs[idx].low_mem = false;
        self.layout();
        let is_newtab = nav::internal_page(&self.tabs[idx].url) == Some("newtab");
        if is_newtab {
            self.focus_address();
        } else if let Some(wv) = &self.tabs[idx].webview {
            let _ = wv.focus();
        }
        self.push_state();
    }

    fn close_tab(&mut self, idx: usize, cf: &mut ControlFlow) {
        if idx >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(idx);
        if !tab.incognito && web_or_file(&tab.url) {
            self.closed.push((tab.url.clone(), tab.title.clone()));
            if self.closed.len() > 25 {
                self.closed.remove(0);
            }
        }
        drop(tab); // frees the tab's page and its memory
        if self.tabs.is_empty() {
            self.quit(cf);
            return;
        }
        if idx < self.active || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1).min(self.tabs.len() - 1);
        }
        self.show_active();
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    fn active_wv(&self) -> Option<&WebView> {
        self.active_tab().and_then(|t| t.webview.as_ref())
    }

    /// Loads a URL the browser (not a web page) chose: address bar, bookmark, menu.
    fn load_in(&mut self, idx: usize, url: &str) {
        let Some(tab) = self.tabs.get_mut(idx) else { return };
        if nav::is_internal(url) {
            *tab.gate.expect_internal.lock().unwrap() = Some(url.to_string());
        } else if nav::scheme_of(url) == "file" {
            *tab.gate.expect_file.lock().unwrap() = Some(url.to_string());
        }
        tab.url = url.to_string();
        tab.title.clear();
        match &tab.webview {
            Some(wv) => {
                let _ = wv.load_url(url);
            }
            None => self.ensure_loaded(idx, idx == self.active),
        }
        self.push_state();
    }

    fn open_page(&mut self, page: &str) {
        let url = nav::internal(page);
        // Reuse a tab already showing this page, else open a new one.
        if let Some(i) = self.tabs.iter().position(|t| t.url == url && !t.incognito) {
            self.switch_to(i);
            return;
        }
        let current_is_newtab = self.active_tab().is_some_and(|t| nav::internal_page(&t.url) == Some("newtab") && !t.incognito);
        if current_is_newtab {
            self.load_in(self.active, &url);
        } else {
            self.new_tab(Some(url), false, false, true);
        }
    }

    // ---------- toolbar ----------

    fn push_state(&self) {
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
            "ram": self.ram,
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
        let (maximized, active) = (self.window.is_maximized(), engine::is_foreground(self.window.hwnd()));
        let _ = self.ui.evaluate_script(&format!("window.feather&&feather.frame({maximized},{active})"));
    }

    fn toast(&self, msg: &str) {
        let _ = self.ui.evaluate_script(&format!("window.feather&&feather.toast({})", json!(msg)));
    }

    fn focus_address(&self) {
        let _ = self.ui.focus();
        let _ = self.ui.evaluate_script("window.feather&&feather.focusAddress()");
    }

    /// Runs when the window comes back to the front (after a click: shortly after). If Windows left
    /// the keyboard on the bare window, give it to the page, or to the address bar on a new tab.
    /// If the user clicked into a page or the toolbar, that already has focus and is left alone.
    fn restore_focus(&self) {
        if !engine::focus_on_frame(self.window.hwnd()) {
            return;
        }
        let Some(tab) = self.active_tab() else { return };
        #[cfg(debug_assertions)]
        eprintln!("[focus] focus was on the frame, restoring");
        if nav::internal_page(&tab.url) == Some("newtab") || tab.webview.is_none() {
            self.focus_address();
        } else if let Some(wv) = &tab.webview {
            let _ = wv.focus();
        }
    }

    fn show_menu(&self, x: f64, y: f64) {
        use muda::{ContextMenu, MenuItem, PredefinedMenuItem, Submenu};
        let bar_shown = self.store.lock().unwrap().settings.show_bookmarks_bar;
        let m = Submenu::new("", true);
        let item = |id: &str, text: &str| MenuItem::with_id(id, text, true, None);
        let sep = || PredefinedMenuItem::separator();
        let items: Vec<Box<dyn muda::IsMenuItem>> = vec![
            Box::new(item("new_tab", "New tab\tCtrl+T")),
            Box::new(item("new_incognito", "New incognito tab\tCtrl+Shift+N")),
            Box::new(item("reopen_tab", "Reopen closed tab\tCtrl+Shift+T")),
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
            m.show_context_menu_for_hwnd(self.window.hwnd(), Some(pos));
        }
    }

    // ---------- commands ----------

    fn run(&mut self, cmd: &str, cf: &mut ControlFlow) {
        match cmd {
            "new_tab" => self.new_tab(None, false, false, false),
            "new_incognito" => self.new_tab(None, true, false, false),
            "close_tab" => self.close_tab(self.active, cf),
            "reopen_tab" => {
                if let Some((url, _)) = self.closed.pop() {
                    self.new_tab(Some(url), false, false, false);
                }
            }
            "next_tab" if !self.tabs.is_empty() => self.switch_to((self.active + 1) % self.tabs.len()),
            "prev_tab" if !self.tabs.is_empty() => self.switch_to((self.active + self.tabs.len() - 1) % self.tabs.len()),
            "tab_last" if !self.tabs.is_empty() => self.switch_to(self.tabs.len() - 1),
            c if c.starts_with("tab_") => {
                if let Ok(n) = c[4..].parse::<usize>() {
                    if n >= 1 && n <= self.tabs.len() {
                        self.switch_to(n - 1);
                    }
                }
            }
            "focus_address" => self.focus_address(),
            "focus_page" => {
                if let Some(wv) = self.active_wv() {
                    let _ = wv.focus();
                }
            }
            "bookmark" => {
                let Some(t) = self.active_tab() else { return };
                if !web_or_file(&t.url) {
                    return;
                }
                let (url, title) = (t.url.clone(), t.display_title());
                let added = self.store.lock().unwrap().toggle_bookmark(&url, &title);
                self.layout();
                self.push_state();
                self.toast(if added { "Bookmarked" } else { "Bookmark removed" });
            }
            "history" | "downloads" | "bookmarks" | "settings" | "about" => self.open_page(cmd),
            "home" => self.load_in(self.active, &nav::newtab()),
            "back" => {
                if let Some(wv) = self.active_wv() {
                    let _ = wv.go_back();
                }
            }
            "forward" => {
                if let Some(wv) = self.active_wv() {
                    let _ = wv.go_forward();
                }
            }
            "reload" => {
                if let Some(wv) = self.active_wv() {
                    let _ = wv.reload();
                }
            }
            "stop" => {
                if let Some(wv) = self.active_wv() {
                    engine::stop(wv);
                }
            }
            "zoom_in" | "zoom_out" | "zoom_reset" => {
                let Some(wv) = self.active_wv() else { return };
                let z = engine::zoom_factor(wv);
                let next = match cmd {
                    "zoom_in" => ZOOM_STEPS.iter().copied().find(|s| *s > z + 0.001).unwrap_or(5.0),
                    "zoom_out" => ZOOM_STEPS.iter().rev().copied().find(|s| *s < z - 0.001).unwrap_or(0.25),
                    _ => 1.0,
                };
                engine::set_zoom(wv, next);
                self.toast(&format!("Zoom {}%", (next * 100.0).round()));
            }
            "find" => {
                if let Some(wv) = self.active_wv() {
                    let _ = wv.focus();
                    if !engine::find(wv, self.window.hwnd()) {
                        self.toast("Click the page, then press Ctrl+F");
                    }
                }
            }
            "print" => {
                if let Some(wv) = self.active_wv() {
                    let _ = wv.print();
                }
            }
            "devtools" => {
                if let Some(wv) = self.active_wv() {
                    wv.open_devtools();
                }
            }
            "fullscreen" => {
                self.fullscreen = !self.fullscreen;
                self.apply_fullscreen();
                if self.fullscreen {
                    self.fullscreen_notice("Full screen. Press F11 to exit.");
                } else if self.notice_until.is_some() {
                    self.end_notice();
                }
            }
            "toggle_bookmarks_bar" => {
                {
                    let mut s = self.store.lock().unwrap();
                    s.settings.show_bookmarks_bar = !s.settings.show_bookmarks_bar;
                    s.save_settings();
                }
                self.layout();
                self.push_state();
            }
            "clear_data" => self.clear_data(),
            "quit" => self.quit(cf),
            _ => {}
        }
    }

    fn apply_fullscreen(&self) {
        let on = self.fullscreen || self.page_fullscreen;
        self.window.set_fullscreen(on.then(|| Fullscreen::Borderless(None)));
        self.layout();
    }

    fn clear_data(&mut self) {
        let ok = engine::confirm(
            self.window.hwnd(),
            "Clear browsing data",
            "Delete your history, download list, cookies, cache and saved site data?\n\nYou will be signed out of websites. Bookmarks and settings are kept.",
        );
        if !ok {
            return;
        }
        engine::clear_browsing_data(&self.ui);
        {
            let mut s = self.store.lock().unwrap();
            s.clear_history();
            s.clear_downloads();
            s.http_allowed.clear();
        }
        self.closed.clear();
        self.toast("Browsing data cleared");
    }

    fn quit(&mut self, cf: &mut ControlFlow) {
        self.save_session();
        self.store.lock().unwrap().flush_history();
        self.tabs.clear();
        *cf = ControlFlow::Exit;
    }

    fn save_session(&self) {
        let mut tabs = Vec::new();
        let mut active = 0;
        for (i, t) in self.tabs.iter().enumerate() {
            if t.incognito || t.url.is_empty() || t.url.len() > store::MAX_URL || nav::internal_page(&t.url) == Some("insecure") {
                continue;
            }
            if i == self.active {
                active = tabs.len();
            }
            tabs.push(SessionTab { url: t.url.clone(), title: t.title.clone() });
        }
        self.store.lock().unwrap().save_session(&store::Session { tabs, active });
    }

    // ---------- events ----------

    fn handle(&mut self, ev: Ev, cf: &mut ControlFlow) {
        #[cfg(debug_assertions)]
        eprintln!("[ev] {ev:?}");
        match ev {
            Ev::Ui(body) => {
                if let Ok(msg) = serde_json::from_str::<UiMsg>(&body) {
                    self.on_ui(msg, cf);
                }
            }
            Ev::Page(id, body) => {
                if let Ok(msg) = serde_json::from_str::<PageMsg>(&body) {
                    self.on_page(id, msg);
                }
            }
            Ev::Title(id, title) => {
                let Some(i) = self.index_of(id) else { return };
                let t = &mut self.tabs[i];
                t.title = store::clip(&title, 300);
                if !t.incognito && matches!(nav::scheme_of(&t.url).as_str(), "http" | "https") && !nav::is_internal(&t.url) {
                    let (url, title) = (t.url.clone(), t.title.clone());
                    self.store.lock().unwrap().update_title(&url, &title);
                }
                self.push_state();
            }
            Ev::NavStart(id) => {
                let Some(i) = self.index_of(id) else { return };
                self.tabs[i].loading = true;
                self.push_state();
            }
            Ev::LoadStarted(id, url) => {
                let Some(i) = self.index_of(id) else { return };
                let t = &mut self.tabs[i];
                if t.url != url {
                    t.title.clear();
                }
                t.url = url;
                t.loading = true;
                self.push_state();
            }
            Ev::Source(id, url) => {
                let Some(i) = self.index_of(id) else { return };
                let t = &mut self.tabs[i];
                // Same-page changes (history.pushState, #fragments) on a loaded page. While a
                // navigation runs, LoadStarted and LoadFinished set the address instead.
                if t.url != url && !url.is_empty() && !t.loading {
                    t.url = url;
                    self.push_state();
                }
            }
            Ev::LoadFinished(id, url) => {
                let Some(i) = self.index_of(id) else { return };
                let t = &mut self.tabs[i];
                t.loading = false;
                t.url = url.clone();
                if !t.incognito && matches!(nav::scheme_of(&url).as_str(), "http" | "https") && !nav::is_internal(&url) {
                    let title = t.title.clone();
                    self.store.lock().unwrap().record_visit(&url, &title);
                }
                self.push_state();
            }
            Ev::Load(id, url) => {
                if let Some(i) = self.index_of(id) {
                    if let Some(wv) = &self.tabs[i].webview {
                        let _ = wv.load_url(&url);
                    }
                }
            }
            Ev::Insecure(id, http_url, cert) => {
                if let Some(i) = self.index_of(id) {
                    let why = if cert { "&why=cert" } else { "" };
                    let url = format!("{}?url={}{why}", nav::internal("insecure"), nav::encode_query(&http_url));
                    self.load_in(i, &url);
                }
            }
            Ev::External(id, url) => {
                // One question at a time, and not again right after one was answered.
                if self.last_external.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
                    return;
                }
                let Some(i) = self.index_of(id) else { return };
                let site = nav::host_of(&self.tabs[i].url).unwrap_or_else(|| "This page".into());
                let app = if nav::scheme_of(&url) == "tel" { "your phone app" } else { "your email app" };
                let text = format!("{site} wants to open {app} with this link:\n\n{}\n\nOpen it?", nav::escape_external(&url));
                self.last_external = Some(Instant::now());
                if engine::confirm(self.window.hwnd(), "Open another app?", &text) {
                    engine::open_external(&url);
                }
                self.last_external = Some(Instant::now());
            }
            Ev::Popup { from, url, background } => {
                if let Some(i) = self.index_of(from) {
                    let incognito = self.tabs[i].incognito;
                    if !matches!(nav::scheme_of(&url).as_str(), "http" | "https" | "blob") || nav::is_internal(&url) {
                        self.toast("Blocked a pop-up with an unsafe address");
                        return;
                    }
                    if i != self.active {
                        self.switch_to(i);
                    }
                    self.new_tab(Some(url), incognito, background, true);
                }
            }
            Ev::PopupBlocked => self.toast("Pop-up blocked"),
            Ev::Blocked(url) => {
                let scheme = nav::scheme_of(&url);
                let msg = match scheme.as_str() {
                    "https" => "Blocked a website from opening a Feather page".to_string(),
                    "file" => "Blocked a website from opening a file on your computer".to_string(),
                    "javascript" | "data" => format!("Blocked an unsafe {scheme}: link"),
                    s if !s.is_empty() => format!("Blocked a link that tried to open an app ({s}:)"),
                    _ => "Blocked an unsafe link".to_string(),
                };
                self.toast(&msg);
            }
            Ev::Download(url, path, private) => {
                self.store.lock().unwrap().add_download(&url, &path, private);
                let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                self.toast(&format!("Downloading {name}"));
            }
            Ev::DownloadDone(url, path, ok) => {
                let d = self.store.lock().unwrap().finish_download(&url, path.as_deref(), ok);
                if let Some(d) = d {
                    let name = Path::new(&d.path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                    self.toast(&if ok { format!("Downloaded {name}") } else { format!("Download failed: {name}") });
                }
            }
            Ev::Cmd(cmd) => self.run(&cmd, cf),
            Ev::Foreground => self.push_frame(),
            Ev::Open(links) => self.open_links(links),
            Ev::PageFullscreen(id, on) => {
                if self.active_tab().is_some_and(|t| t.id == id) || !on {
                    self.page_fullscreen = on;
                    self.apply_fullscreen();
                    if on {
                        let site = self.active_tab().and_then(|t| nav::host_of(&t.url)).unwrap_or_else(|| "This page".into());
                        self.fullscreen_notice(&format!("{site} is now full screen. Press Esc to exit."));
                    } else if self.notice_until.is_some() {
                        self.end_notice();
                    }
                }
            }
            Ev::Audio(id, on) => {
                if let Some(i) = self.index_of(id) {
                    self.tabs[i].audio = on;
                    self.push_state();
                }
            }
            Ev::Live(id, live) => {
                let Some(i) = self.index_of(id) else { return };
                let settings = self.store.lock().unwrap().settings.clone();
                let active = i == self.active;
                let t = &mut self.tabs[i];
                t.live_asked = None;
                #[cfg(debug_assertions)]
                eprintln!("[live] tab {id}: {}", if live { "has a live connection, stays awake" } else { "no live connection" });
                if live {
                    t.live_seen = Some(Instant::now());
                    return;
                }
                t.live_seen = None;
                // Things may have changed while the page answered.
                let playing = t.audio || t.webview.as_ref().is_some_and(engine::is_playing_audio);
                if active || playing {
                    return;
                }
                if let Some(r) = rest_due(t, &settings) {
                    rest(t, r);
                    self.push_state();
                }
            }
        }
    }

    fn on_ui(&mut self, msg: UiMsg, cf: &mut ControlFlow) {
        match msg {
            UiMsg::Ready => {
                self.push_state();
                self.push_frame();
                if self.active_tab().is_some_and(|t| nav::internal_page(&t.url) == Some("newtab")) {
                    self.focus_address();
                }
            }
            UiMsg::Navigate { text } => {
                let engine_name = self.store.lock().unwrap().settings.search_engine.clone();
                if let Some(url) = nav::resolve_input(&text, &engine_name) {
                    self.load_in(self.active, &url);
                    if let Some(wv) = self.active_wv() {
                        let _ = wv.focus();
                    }
                }
            }
            UiMsg::Select { id } => {
                if let Some(i) = self.index_of(id) {
                    self.switch_to(i);
                }
            }
            UiMsg::Close { id } => {
                if let Some(i) = self.index_of(id) {
                    self.close_tab(i, cf);
                }
            }
            UiMsg::Mute { id } => {
                if let Some(i) = self.index_of(id) {
                    let t = &mut self.tabs[i];
                    t.muted = !t.muted;
                    if let Some(wv) = &t.webview {
                        engine::set_muted(wv, t.muted);
                    }
                    self.push_state();
                }
            }
            UiMsg::Run { name } => self.run(&name, cf),
            UiMsg::Menu { x, y } => self.show_menu(x, y),
            UiMsg::Suggest { text } => {
                let list: Vec<serde_json::Value> = self
                    .store
                    .lock()
                    .unwrap()
                    .suggest(&text, 6)
                    .into_iter()
                    .map(|(title, url, kind)| json!({"title": title, "url": url, "kind": kind}))
                    .collect();
                let _ = self.ui.evaluate_script(&format!("window.feather&&feather.suggest({},{})", json!(text), json!(list)));
            }
            UiMsg::Dropdown { height } => {
                self.dropdown = if height.is_finite() { height.clamp(0.0, 420.0) } else { 0.0 };
                if self.dropdown > 0.0 {
                    engine::raise(&self.ui);
                }
                self.layout();
            }
            UiMsg::Open { url, new_tab } => self.open_from_user(url, new_tab),
            UiMsg::Window { action, dir } => match action.as_str() {
                "close" => self.quit(cf),
                "minimize" => self.window.set_minimized(true),
                "zoom" => self.window.set_maximized(!self.window.is_maximized()),
                // The toolbar covers the window's top edge, so it passes on drags that start there.
                "resize" if !self.window.is_maximized() => {
                    let dir = match dir.as_str() {
                        "nw" => ResizeDirection::NorthWest,
                        "ne" => ResizeDirection::NorthEast,
                        _ => ResizeDirection::North,
                    };
                    let _ = self.window.drag_resize_window(dir);
                }
                _ => {}
            },
        }
    }

    /// Bookmarks, history and suggestions: only web (or local file) addresses are accepted.
    fn open_from_user(&mut self, url: String, new_tab: bool) {
        if !web_or_file(&url) || nav::host_of(&url).is_none() && nav::scheme_of(&url) != "file" {
            return;
        }
        if new_tab {
            let incognito = self.active_tab().is_some_and(|t| t.incognito);
            self.new_tab(Some(url), incognito, true, true);
        } else {
            self.load_in(self.active, &url);
            if let Some(wv) = self.active_wv() {
                let _ = wv.focus();
            }
        }
    }

    fn on_page(&mut self, id: TabId, msg: PageMsg) {
        let Some(i) = self.index_of(id) else { return };
        // Check again which internal page is showing: each page may only do its own job.
        let page = nav::internal_page(&self.tabs[i].url).unwrap_or("").to_string();
        if page.is_empty() {
            return;
        }
        match (page.as_str(), msg) {
            ("newtab", PageMsg::Navigate { text }) => {
                let engine_name = self.store.lock().unwrap().settings.search_engine.clone();
                if let Some(url) = nav::resolve_input(&text, &engine_name) {
                    self.load_in(i, &url);
                }
            }
            (_, PageMsg::Open { url, new_tab }) => self.open_from_user(url, new_tab),
            (_, PageMsg::OpenPage { page: p }) => {
                if ["history", "bookmarks", "downloads", "settings", "about"].contains(&p.as_str()) {
                    self.load_in(i, &nav::internal(&p));
                }
            }
            ("history", PageMsg::HistoryRemove { url }) => self.store.lock().unwrap().remove_history(&url),
            ("history", PageMsg::HistoryClear) => self.store.lock().unwrap().clear_history(),
            ("bookmarks", PageMsg::BookmarkRemove { url }) | ("newtab", PageMsg::BookmarkRemove { url }) => {
                self.store.lock().unwrap().remove_bookmark(&url);
                self.push_state();
            }
            ("downloads", PageMsg::DownloadShow { index }) => {
                // The page sends only a position; the path comes from Feather's own list.
                let path = self.store.lock().unwrap().downloads.get(index).map(|d| PathBuf::from(&d.path));
                if let Some(p) = path {
                    if p.exists() {
                        engine::show_in_folder(&p);
                    } else {
                        self.toast("That file was moved or deleted");
                    }
                }
            }
            ("downloads", PageMsg::DownloadsClear) => self.store.lock().unwrap().clear_downloads(),
            ("settings", PageMsg::Set { key, value }) => self.apply_setting(&key, &value),
            ("settings", PageMsg::ClearData) => self.clear_data(),
            ("insecure", PageMsg::AllowHttp { url }) => {
                if nav::scheme_of(&url) == "http" {
                    if let Some(host) = nav::host_of(&url) {
                        self.store.lock().unwrap().http_allowed.insert(host);
                        self.load_in(i, &url);
                    }
                }
            }
            ("insecure", PageMsg::GoBack) => {
                let can_back = self.tabs[i].webview.as_ref().is_some_and(|w| w.can_go_back().unwrap_or(false));
                if can_back {
                    if let Some(wv) = &self.tabs[i].webview {
                        let _ = wv.go_back();
                    }
                } else {
                    self.load_in(i, &nav::newtab());
                }
            }
            _ => {}
        }
    }

    fn apply_setting(&mut self, key: &str, value: &serde_json::Value) {
        let mut s = self.store.lock().unwrap();
        let st = &mut s.settings;
        let as_bool = value.as_bool();
        let as_str = value.as_str().unwrap_or("");
        match key {
            "search_engine" if ["duckduckgo", "google", "bing", "brave", "startpage"].contains(&as_str) => st.search_engine = as_str.into(),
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
            "suspend_background" if as_bool.is_some() => st.suspend_background = as_bool.unwrap(),
            "compress_on_minimize" if as_bool.is_some() => st.compress_on_minimize = as_bool.unwrap(),
            _ => return,
        }
        s.save_settings();
        let settings = s.settings.clone();
        drop(s);
        for t in &self.tabs {
            if let Some(wv) = &t.webview {
                engine::set_tracking_prevention(wv, &settings.tracking_prevention);
                engine::set_smartscreen(wv, settings.smartscreen);
            }
        }
        engine::set_tracking_prevention(&self.ui, &settings.tracking_prevention);
        self.layout();
        self.push_state();
    }

    // ---------- memory saver ----------
    // A background tab goes to sleep after SLEEP_AFTER and is unloaded after the time set in
    // Settings, unless it is playing sound or holds a live connection (see live_connections.js).

    fn tick(&mut self) {
        self.next_tick = Instant::now() + TICK;
        let settings = self.store.lock().unwrap().settings.clone();
        let mut changed = false;

        for (i, t) in self.tabs.iter_mut().enumerate() {
            if i == self.active {
                continue;
            }
            let Some(wv) = t.webview.as_ref() else { continue };
            // Never put a tab that is playing sound to sleep.
            if t.audio || engine::is_playing_audio(wv) {
                continue;
            }
            if !t.low_mem {
                let _ = wv.set_memory_usage_level(MemoryUsageLevel::Low);
                t.low_mem = true;
            }
            match rest_due(t, &settings) {
                None => {}
                // Already asleep, so nothing live can be cut off.
                Some(Rest::Unload) if t.suspended => {
                    rest(t, Rest::Unload);
                    changed = true;
                }
                // Ask the page first: a tab holding a live connection (chat, a call, a live feed)
                // stays awake, or its server would drop it. The answer arrives as Ev::Live.
                Some(_) => {
                    let live_lately = t.live_seen.is_some_and(|at| at.elapsed() < LIVE_RECHECK);
                    let waiting = t.live_asked.is_some_and(|at| at.elapsed() < LIVE_ANSWER_WAIT);
                    if !live_lately && !waiting {
                        t.live_asked = Some(Instant::now());
                        let (p, id) = (self.proxy.clone(), t.id);
                        engine::ask_live(wv, move |live| {
                            let _ = p.send_event(Ev::Live(id, live));
                        });
                    }
                }
            }
        }

        let minimized = self.window.is_minimized();
        if minimized {
            let since = *self.minimized_since.get_or_insert_with(Instant::now);
            // Flushing memory while music or video plays would page it straight back in: skip it then.
            let playing = self.tabs.iter().any(|t| t.audio);
            if settings.compress_on_minimize && !self.compressed && !playing && since.elapsed() > Duration::from_secs(2) {
                engine::compress_memory(&engine::engine_pids(&self.ui));
                self.compressed = true;
            }
        } else if self.minimized_since.take().is_some() {
            self.compressed = false;
            if let Some(t) = self.tabs.get_mut(self.active) {
                if let Some(wv) = &t.webview {
                    let _ = wv.set_memory_usage_level(MemoryUsageLevel::Normal);
                }
                t.low_mem = false;
            }
        }

        if !minimized {
            let ram = engine::memory_bytes(&engine::engine_pids(&self.ui));
            if ram / (1 << 20) != self.ram / (1 << 20) {
                self.ram = ram;
                changed = true;
            }
        }

        if self.last_save.elapsed() > Duration::from_secs(30) {
            self.last_save = Instant::now();
            self.store.lock().unwrap().flush_history();
            self.save_session();
        }
        if changed {
            self.push_state();
        }
    }

    fn on_minimized(&mut self) {
        if self.minimized_since.is_none() {
            self.minimized_since = Some(Instant::now());
            for t in &mut self.tabs {
                if let Some(wv) = &t.webview {
                    if !(t.audio || engine::is_playing_audio(wv)) {
                        let _ = wv.set_memory_usage_level(MemoryUsageLevel::Low);
                        t.low_mem = true;
                    }
                }
            }
            let _ = self.ui.set_memory_usage_level(MemoryUsageLevel::Low);
        }
    }

    fn restore_tabs(&mut self) {
        let (restore, session) = {
            let s = self.store.lock().unwrap();
            (s.settings.restore_session, s.load_session())
        };
        if let Some(session) = session.filter(|s| restore && !s.tabs.is_empty()) {
            // Restored tabs stay unloaded (no memory used) until you click them.
            for st in session.tabs.iter().take(100) {
                if !web_or_file(&st.url) && !nav::is_internal(&st.url) {
                    continue;
                }
                let id = self.next_id;
                self.next_id += 1;
                self.tabs.push(Tab::new(id, false, st.url.clone(), st.title.clone()));
            }
            if !self.tabs.is_empty() {
                self.active = session.active.min(self.tabs.len() - 1);
                self.show_active();
            }
        }
        // A link passed on the command line (e.g. when set as default browser) opens in a new tab.
        self.open_links(instance::launch_links());
        if self.tabs.is_empty() {
            self.new_tab(None, false, false, false);
        }
    }

    /// Opens each link in a new tab, checked like text typed into the address bar, then brings the
    /// window forward. Used for the links Feather starts with and for those another copy hands over.
    fn open_links(&mut self, links: Vec<String>) {
        let engine_name = self.store.lock().unwrap().settings.search_engine.clone();
        for link in links {
            if link.len() > store::MAX_URL {
                continue;
            }
            if let Some(url) = nav::resolve_input(&link, &engine_name) {
                self.new_tab(Some(url), false, false, false);
            }
        }
        if self.window.is_minimized() {
            self.window.set_minimized(false);
        }
        self.window.set_focus();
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

/// What the memory saver should do with a background tab now, if anything.
fn rest_due(t: &Tab, s: &store::Settings) -> Option<Rest> {
    let idle = t.hidden_since?.elapsed();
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
    let window = WindowBuilder::new()
        .with_title("Feather")
        .with_inner_size(tao::dpi::LogicalSize::new(1280.0, 820.0))
        .with_min_inner_size(tao::dpi::LogicalSize::new(520.0, 360.0))
        // No Windows title bar: the toolbar is the top of the window, with its own window buttons.
        // Windows still draws the shadow and handles snapping and resizing at the edges.
        .with_decorations(false)
        .with_undecorated_shadow(true)
        // The logo, from the icon resource build.rs links in (feather.rc): Alt+Tab and the taskbar.
        .with_window_icon(Icon::from_resource(1, None).ok())
        .with_taskbar_icon(Icon::from_resource(1, None).ok())
        .build(&event_loop)
        .expect("could not create the window");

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
        instance::listen(move |links| {
            let _ = p.lock().unwrap().send_event(Ev::Open(links));
        });
    }

    let mut app = match App::new(window, proxy, store) {
        Ok(app) => app,
        Err(e) => {
            let _ = engine::confirm(0, "Feather", &format!("Feather could not start the web engine:\n\n{e}"));
            return;
        }
    };
    app.restore_tabs();
    engine::ignore_lone_alt(app.window.hwnd());
    engine::round_corners(app.window.hwnd());

    event_loop.run(move |event, _, control_flow| {
        match event {
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                let now = Instant::now();
                if app.refocus_at.is_some_and(|t| now >= t) {
                    app.refocus_at = None;
                    app.restore_focus();
                }
                if app.notice_until.is_some_and(|t| now >= t) {
                    app.end_notice();
                }
                if now >= app.next_tick {
                    app.tick();
                }
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => app.quit(control_flow),
            Event::WindowEvent { event: WindowEvent::Resized(size), .. } => {
                if size.width == 0 || size.height == 0 || app.window.is_minimized() {
                    app.on_minimized();
                } else {
                    app.layout();
                    app.push_frame();
                }
            }
            Event::WindowEvent { event: WindowEvent::ScaleFactorChanged { .. }, .. } => app.layout(),
            // Wait a moment so a click that brought the window forward lands first.
            Event::WindowEvent { event: WindowEvent::Focused(focused), .. } => {
                #[cfg(debug_assertions)]
                eprintln!("[focus] window focused={focused}");
                app.push_frame();
                // Back from Alt+Tab, the taskbar or a dialog: hand the keyboard to the page right
                // away, or the first keys typed land on the bare window and are lost. When a click
                // brought the window forward, wait and let the click put the focus where it landed.
                if focused && !engine::mouse_button_down() {
                    app.refocus_at = None;
                    app.restore_focus();
                } else {
                    app.refocus_at = focused.then(|| Instant::now() + Duration::from_millis(200));
                }
            }
            Event::UserEvent(ev) => app.handle(ev, control_flow),
            _ => {}
        }
        if *control_flow != ControlFlow::Exit {
            let wake = [app.refocus_at, app.notice_until].into_iter().flatten().fold(app.next_tick, Instant::min);
            *control_flow = ControlFlow::WaitUntil(wake);
        }
    });
}
