// Stands in for Google AdSense: every ad place is marked as handled, with no ad to show.
(() => {
  const w = window;
  if (w.adsbygoogle && w.adsbygoogle.loaded) return;
  let n = 0;
  const fill = () => {
    const ins = document.querySelector("ins.adsbygoogle:not([data-adsbygoogle-status])");
    if (!ins) return;
    ins.setAttribute("data-adsbygoogle-status", "done");
    ins.setAttribute("data-ad-status", "unfilled");
    const f = document.createElement("iframe");
    f.id = f.name = "aswift_" + ++n;
    f.style.cssText = "left:0;top:0;border:0;width:100%;height:100%";
    ins.append(f);
  };
  const queued = Array.isArray(w.adsbygoogle) ? w.adsbygoogle : [];
  const push = (o) => {
    if (o && typeof o === "object" && typeof o.onReady === "function") setTimeout(o.onReady);
    if (o && typeof o === "object" && o.enable_page_level_ads) return;
    fill();
  };
  w.adsbygoogle = { loaded: true, push };
  w.google_ad_status = 1;
  queued.forEach(push);
})();
