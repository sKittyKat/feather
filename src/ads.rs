//! The ad blocker's rules. A request to an ad network never leaves the computer: Feather answers it
//! itself, with what the network would send when it has no ad to show. A page therefore sees its ad
//! scripts load and report "no ad today", which happens on every site, instead of the errors that
//! give an ad blocker away. Pop-up ads are told from windows you asked for by where they go and by
//! what you clicked (see `popup_is_ad`).

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use crate::nav;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Network {
    Ads,
    /// Sells pop-ups and page takeovers.
    Popups,
}

static NETWORKS: LazyLock<HashMap<&'static str, Network>> = LazyLock::new(|| {
    let mut kind = Network::Ads;
    let mut map = HashMap::new();
    for line in include_str!("ads/networks.txt").lines().map(str::trim) {
        match line {
            "[ads]" => kind = Network::Ads,
            "[popups]" => kind = Network::Popups,
            l if l.is_empty() || l.starts_with('#') => {}
            domain => {
                map.insert(domain, kind);
            }
        }
    }
    map
});

/// The ad network a host belongs to: its listed domain and kind.
fn network(host: &str) -> Option<(&'static str, Network)> {
    let mut rest = host.trim_end_matches('.');
    loop {
        if let Some((domain, kind)) = NETWORKS.get_key_value(rest) {
            return Some((domain, *kind));
        }
        rest = rest.split_once('.')?.1;
    }
}

fn within(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|h| h.ends_with('.'))
}

/// The part of a host that names its site, close enough to tell "same site" from "another site":
/// example.com for www.example.com, example.co.uk for shop.example.co.uk.
fn site(host: &str) -> &str {
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 3 || host.starts_with('[') || labels.iter().all(|l| l.bytes().all(|b| b.is_ascii_digit())) {
        return host;
    }
    let (tld, second) = (labels[labels.len() - 1], labels[labels.len() - 2]);
    let two_part = tld.len() == 2 && (second.len() <= 2 || ["com", "net", "org", "edu", "gov", "gob", "web"].contains(&second));
    let keep = if two_part { 3 } else { 2 };
    let skip: usize = labels[..labels.len() - keep].iter().map(|l| l.len() + 1).sum();
    &host[skip..]
}

fn same_site(a: &str, b: &str) -> bool {
    match (nav::host_of(a), nav::host_of(b)) {
        (Some(a), Some(b)) => site(&a) == site(&b),
        _ => false,
    }
}

fn same_page(a: &str, b: &str) -> bool {
    a.split('#').next() == b.split('#').next()
}

/// The name a site is remembered by when you allow ads on it.
pub fn site_key(url: &str) -> Option<String> {
    if !matches!(nav::scheme_of(url).as_str(), "http" | "https") || nav::is_feather_host(url) {
        return None;
    }
    nav::host_of(url).map(|h| site(&h).to_string())
}

/// Whether you allowed ads on the site at `url`.
pub fn allowed_on<'a>(url: &str, allowed: impl IntoIterator<Item = &'a String>) -> bool {
    nav::host_of(url).is_some_and(|h| allowed.into_iter().any(|a| within(&h, a)))
}

/// Whether a request made by the page at `page` goes to an ad network. A network's own site works.
pub fn is_ad(url: &str, page: &str) -> bool {
    let Some((domain, _)) = nav::host_of(url).and_then(|h| network(&h)) else { return false };
    !nav::host_of(page).is_some_and(|p| within(&p, domain))
}

fn sells_popups(url: &str) -> bool {
    nav::host_of(url).and_then(|h| network(&h)).is_some_and(|(_, k)| k == Network::Popups)
}

/// Whether a page may not send its tab, or a tab it opened, to `url` by itself.
pub fn is_takeover(url: &str, page: &str) -> bool {
    sells_popups(url) && is_ad(url, page)
}

// ---------- answers ----------

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Script,
    Image,
    Document,
    /// fetch, XMLHttpRequest and beacons.
    Data,
}

const PIXEL: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\x00\x00\x00!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

/// What Feather answers for the ad network at `url`: a content type and a body.
pub fn answer(url: &str, kind: Kind) -> (&'static str, &'static [u8]) {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let file = path.rsplit('/').next().unwrap_or("");
    // A page that fetches a script to see whether it is blocked gets the same text.
    let script: Option<&str> = match file {
        "gpt.js" => Some(include_str!("ads/gpt.js")),
        "adsbygoogle.js" => Some(include_str!("ads/adsense.js")),
        "ima3.js" | "ima3_debug.js" => Some(include_str!("ads/ima.js")),
        "apstag.js" => Some(include_str!("ads/apstag.js")),
        "ad_status.js" => Some("window.google_ad_status = 1;"),
        _ => None,
    };
    match kind {
        Kind::Image => ("image/gif", PIXEL),
        Kind::Document => ("text/html; charset=utf-8", b"<!doctype html><title></title>"),
        Kind::Script => ("text/javascript; charset=utf-8", script.unwrap_or("").as_bytes()),
        Kind::Data if script.is_some() => ("text/javascript; charset=utf-8", script.unwrap_or("").as_bytes()),
        Kind::Data if file.ends_with(".gif") || file.ends_with(".png") => ("image/gif", PIXEL),
        Kind::Data => ("text/plain; charset=utf-8", b""),
    }
}

// ---------- pop-ups ----------

/// What the last mouse press or tap in a page landed on (reported by ads/page.js).
#[derive(Clone, PartialEq, Debug)]
pub enum Target {
    /// A link, with its address.
    Link(String),
    /// A button, a field or something else that is plainly there to be clicked.
    Control,
    /// Anything else: text, empty space, the video, or a see-through layer over the page.
    Page,
}

pub struct Click {
    pub at: Instant,
    pub on: Target,
}

/// A click lets a page open windows for about this long (Chromium's own limit).
const CLICK_COUNTS: Duration = Duration::from_secs(5);

impl Click {
    /// Reads a report from ads/page.js: "link <address>", "control", "page", or "none" for a key.
    pub fn parse(report: &str) -> Option<Self> {
        let on = match report.split_once(' ').unwrap_or((report, "")) {
            ("link", href) => Target::Link(href.chars().take(4096).collect()),
            ("control", _) => Target::Control,
            ("page", _) => Target::Page,
            _ => return None,
        };
        Some(Self { at: Instant::now(), on })
    }
}

/// Sites whose windows are never ads: sign-in, payment and share windows open from all kinds of
/// clicks, and one held back by mistake would leave you unable to sign in.
const WELL_KNOWN: &[&str] = &[
    "accounts.google.com", "apple.com", "discord.com", "facebook.com", "github.com", "gitlab.com", "instagram.com", "kakao.com", "line.me", "linkedin.com",
    "live.com", "microsoft.com", "microsoftonline.com", "naver.com", "paypal.com", "pinterest.com", "reddit.com", "spotify.com", "steampowered.com",
    "steamcommunity.com", "stripe.com", "t.me", "telegram.org", "tiktok.com", "twitch.tv", "twitter.com", "wa.me", "whatsapp.com", "x.com", "yahoo.com", "youtube.com",
];

/// Whether a window the page at `page` opens for `url` is an ad. The window needs a click already
/// (see the "Block pop-ups" setting); this tells what you clicked from what a page hung on the
/// click. An ad opens because you clicked anywhere at all, or goes somewhere other than the link
/// you clicked. Sign-in and payment windows open from a button, so they are never held back.
pub fn popup_is_ad(url: &str, page: &str, click: Option<&Click>) -> bool {
    if is_takeover(url, page) {
        return true;
    }
    let click = click.filter(|c| c.at.elapsed() < CLICK_COUNTS).map(|c| &c.on);
    if is_ad(url, page) {
        // A link you can see that leads through an ad company, such as a shop's own ad links.
        return !matches!(click, Some(Target::Link(href)) if href == url);
    }
    if nav::host_of(url).is_some_and(|h| WELL_KNOWN.iter().any(|w| within(&h, w))) {
        return false;
    }
    let blank = url.is_empty() || url.eq_ignore_ascii_case("about:blank");
    let elsewhere = blank || (matches!(nav::scheme_of(url).as_str(), "http" | "https") && !same_site(url, page));
    match click {
        Some(Target::Page) => elsewhere,
        // A link to the page itself ("#") is a button in disguise.
        Some(Target::Link(href)) if href.starts_with("http") && !same_page(href, page) => elsewhere && !same_site(url, href),
        _ => false,
    }
}

/// Whether the last click was on the link that opens this very window: a page that hung an ad on
/// the click has used the click up by the time the link's own window comes.
pub fn is_clicked_link(url: &str, click: Option<&Click>) -> bool {
    click.is_some_and(|c| c.at.elapsed() < Duration::from_secs(1) && c.on == Target::Link(url.into()))
}

/// The script that runs in every page and frame (see ads/page.js). `key` marks its reports to
/// Feather; `allowed` are the sites where you allowed ads.
pub fn page_script(key: &str, allowed: &[String]) -> String {
    include_str!("ads/page.js").replace("__FEATHER_KEY__", key).replace("[\"__FEATHER_ALLOWED__\"]", &serde_json::json!(allowed).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://movies.example/watch";

    fn click(on: Target) -> Option<Click> {
        Some(Click { at: Instant::now(), on })
    }

    #[test]
    fn the_list_is_clean() {
        for d in NETWORKS.keys() {
            assert!(d.contains('.') && !d.contains(['/', '*', ' ', ':']) && **d == d.to_ascii_lowercase(), "{d}");
            assert!(network(d).is_some_and(|(found, _)| found == *d));
        }
        assert!(NETWORKS.len() > 200);
        // Never what sign-ins, payments, captchas, maps, video or site scripts need.
        for ok in [
            "accounts.google.com", "apis.google.com", "www.google.com", "www.gstatic.com", "www.recaptcha.net", "maps.googleapis.com", "ajax.googleapis.com",
            "www.googletagmanager.com", "connect.facebook.net", "www.facebook.com", "appleid.cdn-apple.com", "login.microsoftonline.com", "login.live.com",
            "js.stripe.com", "www.paypal.com", "challenges.cloudflare.com", "hcaptcha.com", "www.youtube.com", "i.ytimg.com", "rr1.googlevideo.com",
            "player.vimeo.com", "platform.twitter.com", "cdn.jsdelivr.net", "shopee.example", "notdoubleclick.net", "doubleclick.net.example",
        ] {
            assert!(network(ok).is_none(), "{ok}");
        }
    }

    #[test]
    fn requests_to_ad_networks() {
        assert!(is_ad("https://securepubads.g.doubleclick.net/tag/js/gpt.js", PAGE));
        assert!(is_ad("https://DoubleClick.net./x", PAGE));
        assert!(!is_ad("https://movies.example/?u=https://doubleclick.net/", PAGE));
        assert!(!is_ad("https://www.taboola.com/app.js", "https://www.taboola.com/"), "a network's own site works");
        assert!(is_ad("https://cdn.taboola.com/app.js", PAGE));
    }

    #[test]
    fn answers_look_like_no_ad() {
        assert!(String::from_utf8_lossy(answer("https://x.net/tag/js/gpt.js?v=1", Kind::Script).1).contains("googletag"));
        assert!(!answer("https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js", Kind::Data).1.is_empty());
        assert_eq!(answer("https://x.net/a.js", Kind::Script), ("text/javascript; charset=utf-8", &b""[..]));
        assert_eq!(answer("https://x.net/a.gif", Kind::Image).0, "image/gif");
    }

    #[test]
    fn sites() {
        assert_eq!(site("www.example.com"), "example.com");
        assert_eq!(site("a.shop.example.co.uk"), "example.co.uk");
        assert_eq!(site("shop.example.com.my"), "example.com.my");
        assert_eq!(site("news.example.my"), "example.my");
        assert_eq!(site("127.0.0.1"), "127.0.0.1");
        assert_eq!(site_key("https://www.example.com/a").as_deref(), Some("example.com"));
        assert_eq!(site_key("https://feather.internal/settings"), None);
        let allowed = vec!["example.com".to_string()];
        assert!(allowed_on("https://m.example.com/", &allowed));
        assert!(!allowed_on("https://notexample.com/", &allowed));
    }

    #[test]
    fn popup_ads() {
        let ad = "https://lucky-prize.example.net/win";
        // A click on nothing in particular, or on a layer over the page.
        assert!(popup_is_ad(ad, PAGE, click(Target::Page).as_ref()));
        assert!(popup_is_ad("about:blank", PAGE, click(Target::Page).as_ref()));
        assert!(!popup_is_ad("https://movies.example/player", PAGE, click(Target::Page).as_ref()), "the site's own window");
        // A link: its own window is fine, another one hung on the click isn't.
        let link = click(Target::Link("https://news.example.org/story".into()));
        assert!(!popup_is_ad("https://news.example.org/story", PAGE, link.as_ref()));
        assert!(popup_is_ad(ad, PAGE, link.as_ref()));
        // The same on the site's own links, but not on "#", which is a button in disguise.
        let own = click(Target::Link("https://movies.example/other-film".into()));
        assert!(popup_is_ad(ad, PAGE, own.as_ref()) && popup_is_ad("about:blank", PAGE, own.as_ref()));
        assert!(!popup_is_ad("https://movies.example/other-film", PAGE, own.as_ref()));
        assert!(!popup_is_ad(ad, PAGE, click(Target::Link(format!("{PAGE}#"))).as_ref()));
        // Sign-in and share windows open from anywhere.
        for w in ["https://accounts.google.com/o/oauth2", "https://www.facebook.com/dialog/oauth", "https://x.com/intent/post"] {
            assert!(!popup_is_ad(w, PAGE, own.as_ref()) && !popup_is_ad(w, PAGE, click(Target::Page).as_ref()), "{w}");
        }
        assert!(is_clicked_link("https://news.example.org/story", link.as_ref()) && !is_clicked_link(ad, link.as_ref()) && !is_clicked_link(ad, None));
        // Buttons may open what they like, except pop-up networks.
        assert!(!popup_is_ad("https://accounts.google.com/o/oauth2", PAGE, click(Target::Control).as_ref()));
        assert!(!popup_is_ad("about:blank", PAGE, click(Target::Control).as_ref()));
        assert!(popup_is_ad("https://www.popads.net/x", PAGE, click(Target::Control).as_ref()));
        // No report (a key press, or an old click) is not held against a window.
        assert!(!popup_is_ad(ad, PAGE, None));
        let old = Click { at: Instant::now().checked_sub(Duration::from_secs(9)).unwrap(), on: Target::Page };
        assert!(!popup_is_ad(ad, PAGE, Some(&old)));
        // An ad company's address opens only from a link that shows it.
        let shop = "https://ad.doubleclick.net/clk?shop";
        assert!(popup_is_ad(shop, PAGE, click(Target::Control).as_ref()));
        assert!(!popup_is_ad(shop, PAGE, click(Target::Link(shop.into())).as_ref()));
    }

    #[test]
    fn click_reports() {
        assert_eq!(Click::parse("link https://a.example/ b").unwrap().on, Target::Link("https://a.example/ b".into()));
        assert_eq!(Click::parse("control").unwrap().on, Target::Control);
        assert_eq!(Click::parse("page").unwrap().on, Target::Page);
        assert!(Click::parse("none").is_none());
    }

    #[test]
    fn the_page_script_gets_its_settings() {
        let js = page_script("k123", &["a.example".into()]);
        assert!(js.contains("k123") && js.contains("[\"a.example\"]") && !js.contains("__FEATHER"));
    }
}
