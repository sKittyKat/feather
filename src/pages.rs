//! Serves Feather's own pages from memory: the toolbar (`feather://ui`) and the internal pages
//! (`feather://internal/...`). Every response carries a strict Content-Security-Policy, refuses
//! to be framed, and is unreadable from other sites.

use crate::nav;
use crate::store::SharedStore;
use serde_json::json;
use std::borrow::Cow;
use wry::http::{Request, Response, StatusCode, header};

const TOOLBAR_HTML: &str = include_str!("../ui/toolbar.html");
const TOOLBAR_CSS: &str = include_str!("../ui/toolbar.css");
const TOOLBAR_JS: &str = include_str!("../ui/toolbar.js");
const PAGE_CSS: &str = include_str!("../ui/page.css");
const PAGE_JS: &str = include_str!("../ui/page.js");

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
                   connect-src 'none'; form-action 'none'; frame-src 'none'; frame-ancestors 'none'; \
                   base-uri 'none'; object-src 'none'";

type Resp = Response<Cow<'static, [u8]>>;

fn respond(status: StatusCode, mime: &str, body: Cow<'static, [u8]>) -> Resp {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header("Content-Security-Policy", CSP)
        .header("X-Frame-Options", "DENY")
        .header("X-Content-Type-Options", "nosniff")
        .header("Referrer-Policy", "no-referrer")
        .header("Cross-Origin-Opener-Policy", "same-origin")
        .header("Cross-Origin-Resource-Policy", "same-origin")
        .header("Permissions-Policy", "camera=(), microphone=(), geolocation=(), clipboard-read=()")
        .header(header::CACHE_CONTROL, "no-store")
        .body(body)
        .unwrap_or_else(|_| Response::new(Cow::Borrowed(&b""[..])))
}

fn not_found() -> Resp {
    respond(StatusCode::NOT_FOUND, "text/plain", Cow::Borrowed(b"Not found"))
}

/// Splits `feather://host/path?query` into (host, path). A port or user name means the address
/// isn't exactly Feather's (`https://feather.internal:8443/...`), so nothing is served for it.
fn parts(req: &Request<Vec<u8>>) -> (String, String) {
    let uri = req.uri();
    let exact = uri.port().is_none() && !uri.authority().is_some_and(|a| a.as_str().contains('@'));
    let host = if exact { uri.host().unwrap_or("").to_ascii_lowercase() } else { String::new() };
    let path = uri.path().trim_start_matches('/').to_string();
    (host, path)
}

pub fn serve_ui(req: Request<Vec<u8>>) -> Resp {
    if req.method() != wry::http::Method::GET {
        return not_found();
    }
    let (host, path) = parts(&req);
    if host != "internal" {
        return not_found();
    }
    match path.as_str() {
        "ui/" | "ui/index.html" => respond(StatusCode::OK, "text/html; charset=utf-8", Cow::Borrowed(TOOLBAR_HTML.as_bytes())),
        "ui/toolbar.css" => respond(StatusCode::OK, "text/css; charset=utf-8", Cow::Borrowed(TOOLBAR_CSS.as_bytes())),
        "ui/toolbar.js" => respond(StatusCode::OK, "text/javascript; charset=utf-8", Cow::Borrowed(TOOLBAR_JS.as_bytes())),
        _ => not_found(),
    }
}

pub fn serve_internal(req: Request<Vec<u8>>, store: &SharedStore) -> Resp {
    if req.method() != wry::http::Method::GET {
        return not_found();
    }
    let (host, path) = parts(&req);
    if host != "internal" {
        return not_found();
    }
    match path.as_str() {
        "page.css" => return respond(StatusCode::OK, "text/css; charset=utf-8", Cow::Borrowed(PAGE_CSS.as_bytes())),
        "page.js" => return respond(StatusCode::OK, "text/javascript; charset=utf-8", Cow::Borrowed(PAGE_JS.as_bytes())),
        _ => {}
    }
    let page = path.trim_end_matches('/');
    if !nav::PAGES.contains(&page) {
        return not_found();
    }
    let data = page_data(page, store);
    let html = render(page, &data);
    respond(StatusCode::OK, "text/html; charset=utf-8", Cow::Owned(html.into_bytes()))
}

fn page_data(page: &str, store: &SharedStore) -> serde_json::Value {
    let s = store.lock().unwrap();
    match page {
        "newtab" => json!({
            "engine": s.settings.search_engine,
            "bookmarks": s.bookmarks.iter().rev().take(10).map(|b| json!({"title": b.title, "url": b.url})).collect::<Vec<_>>(),
            "top": s.top_sites(8).iter().map(|h| json!({"title": h.title, "url": h.url})).collect::<Vec<_>>(),
        }),
        "history" => json!({
            "items": s.history.iter().map(|h| json!({"title": h.title, "url": h.url, "visited": h.visited})).collect::<Vec<_>>(),
        }),
        "bookmarks" => json!({
            "items": s.bookmarks.iter().map(|b| json!({"title": b.title, "url": b.url, "added": b.added})).collect::<Vec<_>>(),
        }),
        "downloads" => json!({
            "items": s.downloads.iter().enumerate().map(|(i, d)| {
                let file = std::path::Path::new(&d.path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                json!({"index": i, "url": d.url, "file": file, "state": d.state, "started": d.started})
            }).collect::<Vec<_>>(),
        }),
        "settings" => json!({
            "settings": s.settings,
            "data_dir": crate::store::Store::data_dir().to_string_lossy(),
        }),
        "about" => json!({
            "version": env!("CARGO_PKG_VERSION"),
            "engine": wry::webview_version().unwrap_or_else(|_| "unknown".into()),
            // Built into the program: MIT asks that the notice goes along with every copy.
            "license": include_str!("../LICENSE"),
        }),
        _ => json!({}),
    }
}

/// Builds the page. Data goes in a non-executable JSON block, escaped so page titles from the
/// web can never break out of it; page.js renders everything with textContent.
fn render(page: &str, data: &serde_json::Value) -> String {
    let json = serde_json::to_string(data)
        .unwrap_or_else(|_| "{}".into())
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    let title = match page {
        "newtab" => "New Tab",
        "history" => "History",
        "bookmarks" => "Bookmarks",
        "downloads" => "Downloads",
        "settings" => "Settings",
        "about" => "About Feather",
        "insecure" => "Not secure",
        _ => "Feather",
    };
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"color-scheme\" content=\"light dark\">\
         <title>{title}</title><link rel=\"stylesheet\" href=\"/page.css\"></head>\
         <body data-page=\"{page}\"><main id=\"app\"></main>\
         <script id=\"data\" type=\"application/json\">{json}</script>\
         <script src=\"/page.js\"></script></body></html>"
    )
}
