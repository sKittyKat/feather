// The ad blocker's part inside pages: it runs in every page and frame before the site's scripts.
// Nothing here can be seen from the page: it leaves no names behind, changes no element a site
// could plant to look for a blocker, and what it wraps on YouTube still reads as built in.
(() => {
  const allowed = ["__FEATHER_ALLOWED__"];
  const hostOf = (origin) => { try { return new URL(origin).hostname; } catch { return ""; } };
  const up = location.ancestorOrigins;
  const top = up.length ? hostOf(up[up.length - 1]) : location.hostname;
  const under = (host, domain) => host === domain || host.endsWith("." + domain);
  if (top === "feather.internal" || allowed.some((d) => under(top, d))) return;
  const host = location.hostname || (up.length ? hostOf(up[0]) : "");

  // ---------- what was clicked ----------
  // Feather is told what a press landed on, so it can tell a window you asked for from an ad
  // that opens wherever you click.
  const view = window.chrome && window.chrome.webview;
  if (view) {
    const post = view.postMessage.bind(view);
    const style = getComputedStyle.bind(window);
    const CONTROL = "button,input,select,textarea,label,summary,option,[contenteditable=''],[contenteditable='true'],[role='button'],[role='link'],[role='menuitem'],[role='tab'],[role='option'],[role='checkbox'],[role='radio'],[role='switch']";
    // A layer over the page, or the whole player: something nobody aims for.
    const huge = (el) => {
      const r = el.getBoundingClientRect();
      const w = Math.min(r.right, innerWidth) - Math.max(r.left, 0), h = Math.min(r.bottom, innerHeight) - Math.max(r.top, 0);
      return w >= 400 && h >= 200 && w * h >= innerWidth * innerHeight * 0.5;
    };
    const what = (e) => {
      let pointer = null;
      for (const el of e.composedPath()) {
        if (!(el instanceof Element)) continue;
        if (el.matches("a[href],area[href]")) return huge(el) ? "page" : "link " + String(el.href);
        if (el.matches(CONTROL)) return huge(el) ? "page" : "control";
        if (style(el).cursor === "pointer") pointer = el; // ends as the outermost of them
      }
      return pointer && !huge(pointer) ? "control" : "page";
    };
    const report = (e) => {
      if (!e.isTrusted) return;
      let on = "none";
      try { if (e.type !== "keydown") on = what(e); } catch { /* an odd page: say nothing about it */ }
      post("__FEATHER_KEY__" + on);
    };
    for (const type of ["pointerdown", "keydown"]) addEventListener(type, report, { capture: true, passive: true });
  }

  // ---------- ads a site serves itself ----------
  const google = /(^|\.)google\.[a-z.]+$/.test(host), youtube = under(host, "youtube.com") || under(host, "youtube-nocookie.com");
  const hide =
    google && location.pathname === "/search" ? "#tads,#tadsb,#bottomads,.commercial-unit-desktop-top,.commercial-unit-desktop-rhs{display:none!important}"
    : under(host, "bing.com") ? "#b_results>.b_ad,.b_adTop,.b_adBottom,#b_context .b_ad{display:none!important}"
    : under(host, "duckduckgo.com") ? "[data-testid='ad'],.result--ad{display:none!important}"
    : under(host, "reddit.com") ? "shreddit-ad-post,shreddit-comments-page-ad,shreddit-comment-tree-ad,.promotedlink{display:none!important}"
    : youtube ? "ytd-ad-slot-renderer,ytd-in-feed-ad-layout-renderer,ytd-promoted-sparkles-web-renderer,ytd-promoted-video-renderer,ytd-display-ad-renderer,ytd-banner-promo-renderer,ytd-statement-banner-renderer,ytd-player-legacy-desktop-watch-ads-renderer,ytm-promoted-sparkles-web-renderer,#masthead-ad,#player-ads,.ytp-ad-overlay-container,ytd-rich-item-renderer:has(>#content>ytd-ad-slot-renderer),ytd-engagement-panel-section-list-renderer[target-id='engagement-panel-ads']{display:none!important}"
    : "";
  if (hide) {
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(hide);
    const put = () => { if (!document.adoptedStyleSheets.includes(sheet)) document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet]; };
    put();
    for (const when of ["DOMContentLoaded", "load"]) addEventListener(when, put);
  }

  // ---------- YouTube ----------
  // Its video ads come from the same place as the videos, so there is no request to answer.
  // Feather takes the list of ads out of what the player is given; an ad that starts anyway is
  // moved to its end.
  if (youtube) {
    const ADS = ["adPlacements", "playerAds", "adSlots", "adBreakHeartbeatParams"];
    const clean = (o) => {
      if (o && typeof o === "object") {
        for (const p of [o, o.playerResponse, o.response, ...(Array.isArray(o) ? o.slice(0, 8).map((x) => x && x.playerResponse) : [])]) {
          if (p && typeof p === "object" && (p.playerAds || p.adPlacements || p.adSlots)) for (const k of ADS) delete p[k];
        }
      }
      return o;
    };
    const wrap = (owner, name, apply) => { owner[name] = new Proxy(owner[name], { apply }); };
    wrap(JSON, "parse", (f, self, args) => clean(Reflect.apply(f, self, args)));
    wrap(Response.prototype, "json", (f, self, args) => Reflect.apply(f, self, args).then(clean));
    let first;
    Object.defineProperty(window, "ytInitialPlayerResponse", { configurable: true, enumerable: true, get: () => first, set: (v) => { first = clean(v); } });
    setInterval(() => {
      const v = document.querySelector(".html5-video-player.ad-showing video");
      if (!v) return;
      if (Number.isFinite(v.duration) && v.currentTime < v.duration - 0.1) v.currentTime = v.duration;
      document.querySelector(".ytp-skip-ad-button,.ytp-ad-skip-button,.ytp-ad-skip-button-modern")?.click();
    }, 400);
  }
})();
