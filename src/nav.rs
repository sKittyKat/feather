//! Address handling and the navigation security policy.
//!
//! Internal pages (new tab, history, settings...) are served from `https://feather.internal/`
//! and the toolbar from `https://feather.internal/ui/`. Nothing there is ever fetched from the
//! network: the engine hands those requests to Feather itself. Sharing one origin lets the
//! toolbar and Feather's pages share one renderer process (less memory). Tabs can never load
//! the toolbar page (it is not in PAGES), and each webview has its own command handler.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const INTERNAL: &str = "https://feather.internal/";
pub const UI: &str = "https://feather.internal/ui/";
pub const PAGES: &[&str] = &["newtab", "history", "bookmarks", "downloads", "settings", "about", "insecure"];

pub fn internal(page: &str) -> String {
    format!("{INTERNAL}{page}")
}

pub fn is_internal(url: &str) -> bool {
    url.starts_with(INTERNAL)
}

/// Any URL on Feather's internal host, whatever its port or user name. Only exact
/// `https://feather.internal/` URLs are Feather's pages; the rest are always refused.
pub fn is_feather_host(url: &str) -> bool {
    host_of(url).is_some_and(|h| h == "feather.internal")
}

/// A file: URL on this computer. `file://server/share` points at a network share, which
/// would send the user's Windows sign-in to that server.
pub fn is_local_file(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.strip_prefix("file:///").is_some_and(|rest| !rest.starts_with(['/', '\\']))
}

/// Compares file: URLs the way Windows compares paths (case and %-escapes don't matter).
fn file_key(url: &str) -> String {
    let b = url.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'\\' { b'/' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).to_lowercase()
}

/// Escapes a mailto:/tel: URL before it goes to another app, as Chrome does: quotes, spaces,
/// backslashes and the like can then never add arguments to that app's command line.
pub fn escape_external(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for b in url.bytes() {
        if b.is_ascii_alphanumeric() || b"!#$%&'()*+,-./:;=?@[]_~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Longest mailto:/tel: link Feather will hand to another app.
pub const MAX_EXTERNAL: usize = 2048;

pub fn internal_page(url: &str) -> Option<&str> {
    let rest = url.strip_prefix(INTERNAL)?;
    let page = rest.split(['?', '#', '/']).next().unwrap_or("");
    PAGES.iter().copied().find(|p| *p == page)
}

pub fn newtab() -> String {
    internal("newtab")
}

/// What the user sees in the address bar.
pub fn display(url: &str) -> String {
    if let Some(page) = internal_page(url) {
        if page == "newtab" {
            return String::new();
        }
        return format!("feather://{page}");
    }
    url.to_string()
}

/// "https", "http", "internal" or "other": drives the padlock / "Not secure" badge.
pub fn security(url: &str) -> &'static str {
    if is_internal(url) {
        "internal"
    } else if url.starts_with("https://") {
        "https"
    } else if url.starts_with("http://") {
        "http"
    } else {
        "other"
    }
}

pub fn scheme_of(url: &str) -> String {
    url.split_once(':').map(|(s, _)| s.to_ascii_lowercase()).unwrap_or_default()
}

/// Host of an absolute URL, lower-case, without user info or port.
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = if let Some(stripped) = host_port.strip_prefix('[') {
        // IPv6 literal
        format!("[{}]", stripped.split(']').next()?)
    } else {
        host_port.split(':').next()?.to_string()
    };
    if host.is_empty() { None } else { Some(host.to_ascii_lowercase()) }
}

pub fn is_local_host(host: &str) -> bool {
    host == "localhost" || host.ends_with(".localhost") || host == "127.0.0.1" || host == "[::1]"
}

/// The address that searches `engine` for `query`. `safe` is the SafeSearch choice from Settings:
/// "off", "moderate" or "strict" goes along in the engine's own parameter, anything else leaves
/// it to the engine's own setting. An engine can still overrule it: Google keeps SafeSearch locked
/// where local law requires it, and Bing until you confirm your age with it. Google has no
/// parameter for its middle setting (blur), so Moderate leaves Google as it is.
pub fn search_url(engine: &str, safe: &str, query: &str) -> String {
    let q = encode_query(query);
    let pick = |off, moderate, strict| match safe {
        "off" => off,
        "moderate" => moderate,
        "strict" => strict,
        _ => "",
    };
    let (base, safe_param) = match engine {
        "google" => ("https://www.google.com/search?q=", pick("&safe=off", "", "&safe=active")),
        "bing" => ("https://www.bing.com/search?q=", pick("&adlt=off", "&adlt=moderate", "&adlt=strict")),
        "brave" => ("https://search.brave.com/search?q=", pick("&safesearch=off", "&safesearch=moderate", "&safesearch=strict")),
        "startpage" => ("https://www.startpage.com/do/search?q=", pick("&qadf=none", "&qadf=moderate", "&qadf=heavy")),
        _ => ("https://duckduckgo.com/?q=", pick("&kp=-2", "&kp=-1", "&kp=1")),
    };
    format!("{base}{q}{safe_param}")
}

pub fn encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Turns whatever was typed in the address bar into a URL to load.
/// Anything that is not a web address becomes a search, so typed `javascript:`,
/// `data:` or `file:` text can never run or open anything.
pub fn resolve_input(text: &str, engine: &str, safe: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(rest) = t.strip_prefix("feather://") {
        let page = rest.trim_end_matches('/');
        return Some(if PAGES.contains(&page) && page != "insecure" { internal(page) } else { newtab() });
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        if t.contains(char::is_whitespace) || host_of(t).is_none() {
            return Some(search_url(engine, safe, t));
        }
        return Some(t.to_string());
    }
    if lower == "about:blank" {
        return Some("about:blank".into());
    }
    // Local files, typed by the user: file:///C:/... or C:\...
    if lower.starts_with("file:///") {
        return Some(t.to_string());
    }
    let b = t.as_bytes();
    if b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') {
        return Some(format!("file:///{}", t.replace('\\', "/")));
    }
    if looks_like_address(t) {
        let host = t.split(['/', '?', '#']).next().unwrap_or("");
        let host_only = host.rsplit('@').next().unwrap_or(host).split(':').next().unwrap_or("");
        // HTTPS first: typed addresses go to the secure version. Local dev servers stay on http.
        let scheme = if is_local_host(&host_only.to_ascii_lowercase()) { "http" } else { "https" };
        return Some(format!("{scheme}://{t}"));
    }
    Some(search_url(engine, safe, t))
}

fn looks_like_address(t: &str) -> bool {
    if t.contains(char::is_whitespace) || t.contains("://") {
        return false;
    }
    let host = t.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or(host);
    let name = host.split(':').next().unwrap_or("");
    if name.eq_ignore_ascii_case("localhost") || name.to_ascii_lowercase().ends_with(".localhost") {
        return true;
    }
    if host.contains(':') {
        // something:123 is an address, something:text is not (e.g. "javascript:alert(1)")
        let port = host.rsplit(':').next().unwrap_or("");
        if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
    }
    let labels: Vec<&str> = name.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|l| l.is_empty()) {
        return false;
    }
    let valid = |l: &str| l.chars().all(|c| c.is_alphanumeric() || c == '-');
    if !labels.iter().all(|l| valid(l)) {
        return false;
    }
    let tld = labels[labels.len() - 1];
    // IPv4 address, or a top-level domain made of letters
    labels.iter().all(|l| l.chars().all(|c| c.is_ascii_digit())) || (tld.len() >= 2 && tld.chars().all(|c| c.is_alphabetic()))
}

/// Per-tab state the engine callbacks need while a navigation is being decided.
#[derive(Default)]
pub struct TabGate {
    /// An internal page the browser itself is about to open in this tab (exact URL).
    pub expect_internal: Mutex<Option<String>>,
    /// A file: URL the user opened from the address bar or a bookmark (exact URL).
    pub expect_file: Mutex<Option<String>>,
    /// URL of the page currently shown.
    pub current: Mutex<String>,
    /// The http address Feather just switched to https, while that attempt is fresh.
    pub upgrade: Mutex<Option<Upgrade>>,
    /// The page on its way: what it loads can come before `current` says so.
    pub next: Mutex<String>,
    /// The last address Feather itself loaded here (typed, a bookmark), not a page's doing.
    pub asked: Mutex<String>,
    /// What the last click in the page landed on (see ads::popup_is_ad).
    pub click: Mutex<Option<crate::ads::Click>>,
    /// A page opened this tab, and nobody has clicked in it yet.
    pub opened_by_page: AtomicBool,
    /// The engine's name for the ad blocker's page script in this tab.
    pub ad_script: Mutex<Option<String>>,
}

impl TabGate {
    /// A website's message: the ad blocker's page script reporting a click, or nothing of ours.
    pub fn clicked(&self, msg: &str) {
        if let Some(report) = msg.strip_prefix(crate::engine::live_key()) {
            *self.click.lock().unwrap() = crate::ads::Click::parse(report);
            self.opened_by_page.store(false, Ordering::Relaxed);
        }
    }
}

pub struct Upgrade {
    pub host: String,
    pub http_url: String,
    pub https_url: String,
    pub at: Instant,
    /// The engine's id for the https navigation, once it has started. Server redirects keep
    /// the same id, so only the site itself can send that navigation back to http.
    pub nav_id: Option<u64>,
}

impl Upgrade {
    pub fn is_fresh(&self) -> bool {
        self.at.elapsed() < Duration::from_secs(15)
    }
}

pub enum Decision {
    Allow,
    Block,
    /// Plain http: load this https URL instead.
    Upgrade(String),
    /// The site does not seem to support https: show the warning page for this http URL.
    Warn(String),
    /// mailto: / tel: link the user clicked: ask before handing it to another app.
    External(String),
}

#[derive(Default)]
pub struct NavInfo<'a> {
    pub url: &'a str,
    /// The engine's id for this navigation (kept across server redirects).
    pub nav_id: u64,
    /// Back/forward or reload of an entry the tab already has.
    pub history_nav: bool,
    /// The server answered the previous request of this navigation with a redirect to here.
    pub redirected: bool,
    /// Started by a click or key press, not by a script on its own.
    pub user_initiated: bool,
}

pub fn decide(info: &NavInfo, gate: &TabGate, https_first: bool, http_allowed: impl Fn(&str) -> bool) -> Decision {
    let url = info.url;
    match scheme_of(url).as_str() {
        "https" => {
            if is_internal(url) {
                // Web pages can never open Feather's own pages, not even through a redirect:
                // only the browser itself (exact URL, one use), or back/forward/reload.
                let expected = gate.expect_internal.lock().unwrap().take();
                if internal_page(url).is_none() || info.redirected {
                    return Decision::Block;
                }
                return if expected.as_deref() == Some(url) || info.history_nav { Decision::Allow } else { Decision::Block };
            }
            if is_feather_host(url) {
                return Decision::Block;
            }
            if let Some(u) = gate.upgrade.lock().unwrap().as_mut() {
                if u.nav_id.is_none() && u.https_url == url {
                    u.nav_id = Some(info.nav_id);
                }
            }
            Decision::Allow
        }
        "http" => {
            let Some(host) = host_of(url) else { return Decision::Block };
            if !https_first || is_local_host(&host) || http_allowed(&host) {
                return Decision::Allow;
            }
            let mut up = gate.upgrade.lock().unwrap();
            if let Some(u) = up.as_ref().filter(|u| u.host == host && u.is_fresh()) {
                // The https version sent us straight back to http: by a server redirect of that
                // very navigation, or by the https page itself without a click. The site doesn't
                // work over https. A page elsewhere asking for http just gets upgraded again.
                let on_its_own = host_of(&gate.current.lock().unwrap()).as_deref() == Some(host.as_str());
                if (info.redirected && u.nav_id == Some(info.nav_id)) || (on_its_own && !info.user_initiated) {
                    *up = None;
                    return Decision::Warn(url.to_string());
                }
            }
            let https_url = format!("https://{}", &url["http://".len()..]);
            *up = Some(Upgrade { host, http_url: url.to_string(), https_url: https_url.clone(), at: Instant::now(), nav_id: None });
            Decision::Upgrade(https_url)
        }
        "about" => {
            if url.eq_ignore_ascii_case("about:blank") { Decision::Allow } else { Decision::Block }
        }
        // Same-origin blobs (generated files, PDF viewers) are fine.
        "blob" => Decision::Allow,
        "file" => {
            // Only files on this computer, and only when the user opened one themselves, a
            // local page links to another, or going back/forward.
            let expected = gate.expect_file.lock().unwrap().take();
            if !is_local_file(url) {
                return Decision::Block;
            }
            let expected = expected.is_some_and(|e| file_key(&e) == file_key(url));
            let from_file = scheme_of(&gate.current.lock().unwrap()) == "file";
            if expected || from_file || info.history_nav { Decision::Allow } else { Decision::Block }
        }
        // Only a link the user clicked, and never an endless loop of prompts.
        "mailto" | "tel" if info.user_initiated && url.len() <= MAX_EXTERNAL => Decision::External(url.to_string()),
        // javascript:, data:, view-source:, edge:, and every app protocol (ms-settings:, steam:,
        // zoommtg: ...) are blocked: they are common ways for web pages to attack the computer.
        _ => Decision::Block,
    }
}

/// Navigations inside a frame (iframe). Frames may show web content, but never Feather's own
/// pages, network shares or app links; local files only inside a local page.
pub fn frame_allowed(url: &str, top: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    match scheme_of(url).as_str() {
        "http" | "https" => !is_feather_host(url),
        "about" => lower.starts_with("about:blank") || lower.starts_with("about:srcdoc"),
        "blob" | "data" | "javascript" => true,
        "file" => scheme_of(top) == "file" && is_local_file(url),
        _ => false,
    }
}

/// Addresses a page may open in a pop-up or new tab: web pages, pages it made itself (blob:),
/// and an empty window (about:blank) that the page fills in or sends on, as many sign-in
/// scripts do. Never Feather's own pages, files or app links; the new tab's navigations then
/// go through `decide` like any other.
pub fn popup_allowed(url: &str) -> bool {
    match scheme_of(url).as_str() {
        "http" | "https" => !is_feather_host(url),
        "blob" => true,
        "about" => url.eq_ignore_ascii_case("about:blank"),
        "" => url.is_empty(),
        _ => false,
    }
}

/// Whether a failed https attempt should offer the http site (behind the warning page), and
/// why: `Some(true)` for a certificate problem, `Some(false)` when https just doesn't answer.
/// Name lookups, cancelled loads and sign-in prompts never fall back.
pub fn fallback_reason(status: i32) -> Option<bool> {
    match status {
        1 | 2 | 4 | 5 => Some(true),  // certificate wrong name, expired, revoked, invalid
        3 | 13 | 14 | 15 | 17 | 18 => None, // client certificate, DNS, cancelled, redirect, auth
        _ => Some(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popups() {
        assert!(popup_allowed("https://accounts.google.com/o/oauth2/v2/auth?client_id=x"));
        assert!(popup_allowed("http://example.com/"));
        assert!(popup_allowed("about:blank"));
        assert!(popup_allowed(""));
        assert!(popup_allowed("blob:https://example.com/1234"));
        assert!(!popup_allowed("https://feather.internal/settings"));
        assert!(!popup_allowed("https://user@feather.internal:8080/history"));
        assert!(!popup_allowed("about:settings"));
        assert!(!popup_allowed("file:///C:/Windows/win.ini"));
        assert!(!popup_allowed("javascript:alert(1)"));
        assert!(!popup_allowed("data:text/html,hi"));
        assert!(!popup_allowed("ms-settings:privacy"));
    }

    #[test]
    fn typed_input() {
        assert_eq!(resolve_input("example.com", "duckduckgo", "engine").unwrap(), "https://example.com");
        assert_eq!(resolve_input("localhost:3000", "duckduckgo", "engine").unwrap(), "http://localhost:3000");
        assert_eq!(resolve_input("192.168.1.1", "duckduckgo", "engine").unwrap(), "https://192.168.1.1");
        assert!(resolve_input("rust language", "duckduckgo", "engine").unwrap().starts_with("https://duckduckgo.com/?q=rust+language"));
        assert!(resolve_input("javascript:alert(1)", "duckduckgo", "engine").unwrap().starts_with("https://duckduckgo.com/"));
        assert!(resolve_input("data:text/html,hi", "duckduckgo", "engine").unwrap().starts_with("https://duckduckgo.com/"));
        assert_eq!(resolve_input("file:///C:/x.html", "duckduckgo", "engine").unwrap(), "file:///C:/x.html");
        assert_eq!(resolve_input(r"C:\docs\a.pdf", "duckduckgo", "engine").unwrap(), "file:///C:/docs/a.pdf");
        assert_eq!(resolve_input("feather://history", "google", "engine").unwrap(), internal("history"));
        assert_eq!(resolve_input("feather://insecure", "google", "engine").unwrap(), newtab());
        assert_eq!(resolve_input("feather://nope", "google", "engine").unwrap(), newtab());
    }

    #[test]
    fn safe_search_goes_with_every_search() {
        assert_eq!(search_url("duckduckgo", "off", "a b"), "https://duckduckgo.com/?q=a+b&kp=-2");
        assert_eq!(search_url("duckduckgo", "strict", "a"), "https://duckduckgo.com/?q=a&kp=1");
        assert_eq!(search_url("brave", "off", "a"), "https://search.brave.com/search?q=a&safesearch=off");
        assert_eq!(search_url("startpage", "moderate", "a"), "https://www.startpage.com/do/search?q=a&qadf=moderate");
        assert_eq!(search_url("bing", "strict", "a"), "https://www.bing.com/search?q=a&adlt=strict");
        assert_eq!(search_url("google", "off", "a"), "https://www.google.com/search?q=a&safe=off");
        assert_eq!(search_url("google", "moderate", "a"), "https://www.google.com/search?q=a");
        assert_eq!(search_url("duckduckgo", "engine", "a"), "https://duckduckgo.com/?q=a");
        assert_eq!(resolve_input("cats", "brave", "off").unwrap(), "https://search.brave.com/search?q=cats&safesearch=off");
        // Addresses are left alone, only searches get it.
        assert_eq!(resolve_input("example.com/?q=1", "duckduckgo", "off").unwrap(), "https://example.com/?q=1");
    }

    #[test]
    fn hosts() {
        assert_eq!(host_of("https://user:pw@Example.com:8443/a?b").unwrap(), "example.com");
        assert_eq!(host_of("http://[::1]:8080/").unwrap(), "[::1]");
        assert!(host_of("https:///nohost").is_none());
    }

    fn nav(url: &str) -> NavInfo<'_> {
        NavInfo { url, ..Default::default() }
    }

    fn blocked(d: Decision) -> bool {
        matches!(d, Decision::Block)
    }

    #[test]
    fn web_pages_cannot_open_internal_pages() {
        let gate = TabGate::default();
        *gate.current.lock().unwrap() = "https://evil.example/".into();
        let settings = nav("https://feather.internal/settings");
        assert!(blocked(decide(&settings, &gate, true, |_| false)));
        *gate.expect_internal.lock().unwrap() = Some("https://feather.internal/settings".into());
        assert!(matches!(decide(&settings, &gate, true, |_| false), Decision::Allow));
        // the permission is used up after one navigation
        assert!(blocked(decide(&settings, &gate, true, |_| false)));
        // the expected URL must match exactly (a forged warning page is not "the same page")
        *gate.expect_internal.lock().unwrap() = Some("https://feather.internal/insecure?url=http%3A%2F%2Fa.com%2F".into());
        assert!(blocked(decide(&nav("https://feather.internal/insecure?url=http%3A%2F%2Fbank.com%2F"), &gate, true, |_| false)));
        // not even from an internal page, through a redirect
        *gate.current.lock().unwrap() = "https://feather.internal/history".into();
        let redirect = NavInfo { url: "https://feather.internal/insecure?url=x", redirected: true, history_nav: true, ..Default::default() };
        assert!(blocked(decide(&redirect, &gate, true, |_| false)));
        assert!(blocked(decide(&nav("https://feather.internal/settings"), &gate, true, |_| false)));
        // Feather's host on another port is never served as a normal site
        assert!(blocked(decide(&nav("https://feather.internal:8443/settings"), &gate, true, |_| false)));
    }

    #[test]
    fn https_first() {
        let gate = TabGate::default();
        let http = nav("http://example.com/x");
        match decide(&http, &gate, true, |_| false) {
            Decision::Upgrade(u) => assert_eq!(u, "https://example.com/x"),
            _ => panic!("expected upgrade"),
        }
        // the https navigation starts and gets id 7
        let https = NavInfo { url: "https://example.com/x", nav_id: 7, ..Default::default() };
        assert!(matches!(decide(&https, &gate, true, |_| false), Decision::Allow));
        // a page elsewhere asking for the same http address again is just upgraded again
        assert!(matches!(decide(&http, &gate, true, |_| false), Decision::Upgrade(_)));
        let https = NavInfo { url: "https://example.com/x", nav_id: 8, ..Default::default() };
        decide(&https, &gate, true, |_| false);
        // a redirect from another navigation doesn't count
        let other = NavInfo { url: "http://example.com/x", nav_id: 99, redirected: true, ..Default::default() };
        assert!(matches!(decide(&other, &gate, true, |_| false), Decision::Upgrade(_)));
        let https = NavInfo { url: "https://example.com/x", nav_id: 9, ..Default::default() };
        decide(&https, &gate, true, |_| false);
        // the server redirects that very navigation back to http: warn instead of looping
        let back = NavInfo { url: "http://example.com/x", nav_id: 9, redirected: true, ..Default::default() };
        assert!(matches!(decide(&back, &gate, true, |_| false), Decision::Warn(_)));
        assert!(matches!(decide(&http, &gate, true, |h| h == "example.com"), Decision::Allow));
        assert!(matches!(decide(&nav("http://localhost:8080/"), &gate, true, |_| false), Decision::Allow));
    }

    #[test]
    fn https_page_bouncing_to_http_gets_the_warning() {
        let gate = TabGate::default();
        decide(&nav("http://old.example/"), &gate, true, |_| false);
        decide(&NavInfo { url: "https://old.example/", nav_id: 3, ..Default::default() }, &gate, true, |_| false);
        *gate.current.lock().unwrap() = "https://old.example/".into();
        // a click on an http link of the same site is not a bounce
        let click = NavInfo { url: "http://old.example/", nav_id: 4, user_initiated: true, ..Default::default() };
        assert!(matches!(decide(&click, &gate, true, |_| false), Decision::Upgrade(_)));
        decide(&NavInfo { url: "https://old.example/", nav_id: 5, ..Default::default() }, &gate, true, |_| false);
        // the page sending itself back to http on its own is
        let script = NavInfo { url: "http://old.example/", nav_id: 6, ..Default::default() };
        assert!(matches!(decide(&script, &gate, true, |_| false), Decision::Warn(_)));
    }

    #[test]
    fn dangerous_schemes_blocked() {
        let gate = TabGate::default();
        for u in ["javascript:alert(1)", "data:text/html,x", "ms-settings:privacy", "file:///C:/Windows/win.ini", "view-source:https://a.com", "search-ms:query=x", "feather://history"] {
            assert!(blocked(decide(&nav(u), &gate, true, |_| false)), "{u}");
        }
    }

    #[test]
    fn mail_links_need_a_click() {
        let gate = TabGate::default();
        assert!(blocked(decide(&nav("mailto:a@b.c"), &gate, true, |_| false)));
        let click = NavInfo { url: "mailto:a@b.c", user_initiated: true, ..Default::default() };
        assert!(matches!(decide(&click, &gate, true, |_| false), Decision::External(_)));
        let long = format!("mailto:a@b.c?body={}", "x".repeat(MAX_EXTERNAL));
        assert!(blocked(decide(&NavInfo { url: &long, user_initiated: true, ..Default::default() }, &gate, true, |_| false)));
        assert_eq!(escape_external(r#"mailto:a@b.c   " /a "C:\x.docx"#), "mailto:a@b.c%20%20%20%22%20/a%20%22C:%5Cx.docx");
        assert_eq!(escape_external("tel:+1-555-0100"), "tel:+1-555-0100");
    }

    #[test]
    fn files() {
        let gate = TabGate::default();
        *gate.expect_file.lock().unwrap() = Some("file:///C:/My Docs/a.html".into());
        assert!(matches!(decide(&nav("file:///c:/My%20Docs/a.html"), &gate, true, |_| false), Decision::Allow));
        // the user opened a different file than this one
        *gate.expect_file.lock().unwrap() = Some("file:///C:/a.html".into());
        assert!(blocked(decide(&nav("file:///C:/Windows/win.ini"), &gate, true, |_| false)));
        // a local page may link to other local files, but never to a network share
        *gate.current.lock().unwrap() = "file:///C:/a.html".into();
        assert!(matches!(decide(&nav("file:///C:/b.html"), &gate, true, |_| false), Decision::Allow));
        for share in ["file://attacker/share/x", "file:////attacker/share/x", "file:///\\\\attacker\\x"] {
            assert!(blocked(decide(&nav(share), &gate, true, |_| false)), "{share}");
        }
    }

    #[test]
    fn frames() {
        let top = "https://site.example/";
        assert!(frame_allowed("https://video.example/embed", top));
        assert!(frame_allowed("about:srcdoc", top));
        assert!(!frame_allowed("https://feather.internal/settings", top));
        assert!(!frame_allowed("search-ms:query=x", top));
        assert!(!frame_allowed("ms-settings:display", top));
        assert!(!frame_allowed("mailto:a@b.c", top));
        assert!(!frame_allowed("file:///C:/x.html", top));
        assert!(frame_allowed("file:///C:/x.html", "file:///C:/index.html"));
        assert!(!frame_allowed("file://attacker/x", "file:///C:/index.html"));
    }

    #[test]
    fn https_failures() {
        assert_eq!(fallback_reason(2), Some(true));
        assert_eq!(fallback_reason(12), Some(false));
        assert_eq!(fallback_reason(13), None);
        assert_eq!(fallback_reason(14), None);
    }
}
