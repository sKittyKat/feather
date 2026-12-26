// Feather's internal pages. Data arrives in the #data JSON block; all of it is rendered with
// textContent (never innerHTML), and links are only made for http(s) addresses.
"use strict";
(() => {
  const page = document.body.dataset.page;
  const data = JSON.parse(document.getElementById("data").textContent || "{}");
  const app = document.getElementById("app");
  const send = (msg) => window.ipc.postMessage(JSON.stringify(msg));

  const el = (tag, attrs, ...kids) => {
    const e = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs || {})) {
      if (k === "class") e.className = v;
      else if (k === "text") e.textContent = v;
      else if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
      else e.setAttribute(k, v);
    }
    for (const kid of kids) if (kid != null) e.append(kid);
    return e;
  };
  const svg = (...paths) => {
    const ns = "http://www.w3.org/2000/svg";
    const s = document.createElementNS(ns, "svg");
    s.setAttribute("viewBox", "0 0 16 16");
    for (const d of paths) {
      const p = document.createElementNS(ns, "path");
      p.setAttribute("d", d);
      s.append(p);
    }
    return s;
  };
  const ICON = {
    // The Feather logo (small-size cut), filled; drawn on a 256 grid.
    feather: () => { const s = svg("M228.84 17.00A159.95 159.95 0 0 1 219.90 100.62L131.06 100.62A10.08 10.08 0 0 0 131.06 120.79L210.35 120.79A159.95 159.95 0 0 1 60.13 202.00L25.13 237.00A11.52 11.52 0 0 1 8.84 220.70L50.49 179.05A228.51 228.51 0 0 1 228.84 17.00Z"); s.setAttribute("viewBox", "0 0 256 256"); s.classList.add("mark"); return s; },
    search: () => svg("M11.2 7a4.2 4.2 0 1 1-8.4 0 4.2 4.2 0 0 1 8.4 0z", "M10.2 10.2 14 14"),
    close: () => svg("M4.5 4.5l7 7", "M11.5 4.5l-7 7"),
    image: () => svg("M2.5 3.5h11v9h-11z", "M3 11.2l3-3.2 2.2 2.2 2.3-2.4 2.7 2.8", "M5.6 6v.1"),
    video: () => svg("M2.5 4h11v8h-11z", "M6.8 6.2v3.6L10 8z"),
    audio: () => svg("M6 11.8V4l6.5-1.3v7.8", "M6 11.8a1.7 1.7 0 1 1-3.4 0 1.7 1.7 0 0 1 3.4 0z", "M12.5 10.5a1.7 1.7 0 1 1-3.4 0 1.7 1.7 0 0 1 3.4 0z"),
    archive: () => svg("M3 2.5h10v11H3z", "M8 2.5v1.4M8 5.2v1.4", "M7 8.2h2v2.4H7z"),
    document: () => svg("M4 2h5l3 3v9H4z", "M9 2v3h3", "M6 8.2h4M6 10.7h4"),
    program: () => svg("M2.5 3h11v10h-11z", "M2.5 5.8h11", "M4.4 4.4v.1M6.2 4.4v.1"),
    file: () => svg("M4 2h5l3 3v9H4z", "M9 2v3h3"),
    warn: () => svg("M8 2 14.5 13.5h-13z", "M8 6.5v3.2", "M8 11.6v.2"),
  };

  const isWeb = (u) => /^https?:\/\//i.test(u);
  const hostOf = (u) => { try { return new URL(u).hostname.replace(/^www\./, ""); } catch { return ""; } };
  // A tinted letter stands in for a site's icon: no favicon requests, so nothing to track.
  const COLORS = ["#0a84ff", "#30b14e", "#ff453a", "#bf5af2", "#ff9f0a", "#32ade6", "#ff375f", "#8e8e93"];
  const letter = (url, title, cls = "letter") => {
    const host = hostOf(url);
    const label = (host || title || "?").trim();
    let h = 0;
    for (const c of host || label) h = (h * 31 + c.charCodeAt(0)) >>> 0;
    const e = el("span", { class: cls, text: label ? label[0].toUpperCase() : "?", "aria-hidden": "true" });
    const color = COLORS[h % COLORS.length];
    e.style.color = color;
    e.style.background = color + "29";
    return e;
  };
  // A link that opens normally (middle/ctrl-click open a new tab). Non-web addresses go
  // through Feather instead of becoming clickable links.
  const link = (url, text, cls) => {
    if (isWeb(url)) return el("a", { href: url, rel: "noreferrer", class: cls || "", text });
    return el("a", { href: "#", class: cls || "", text, onclick: (e) => { e.preventDefault(); send({ cmd: "open", url, new_tab: e.ctrlKey }); } });
  };
  const fmtTime = (s) => new Date(s * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const fmtDay = (s) => {
    const d = new Date(s * 1000);
    const today = new Date();
    const y = new Date(); y.setDate(today.getDate() - 1);
    if (d.toDateString() === today.toDateString()) return "Today";
    if (d.toDateString() === y.toDateString()) return "Yesterday";
    return d.toLocaleDateString([], { weekday: "long", year: "numeric", month: "long", day: "numeric" });
  };
  const header = (title, lead, right) =>
    el("div", { class: "head" }, el("div", null, el("h1", { text: title }), lead ? el("p", { class: "lead", text: lead }) : null), right || null);
  const filterBox = (placeholder, onInput) => el("input", { class: "filter", type: "search", placeholder, oninput: (e) => onInput(e.target.value.toLowerCase()) });

  // ---------- pages ----------
  const pages = {
    newtab() {
      const input = el("input", { type: "text", placeholder: "Search or enter website name", autocomplete: "off", spellcheck: "false", "aria-label": "Search or enter website name" });
      input.addEventListener("keydown", (e) => {
        if (e.key === "Enter" && input.value.trim()) send({ cmd: "navigate", text: input.value });
      });
      app.append(
        el("div", { class: "brand" }, ICON.feather(), el("span", { text: "Feather" })),
        el("div", { class: "search" }, ICON.search(), input),
      );
      // Like Safari's start page: your bookmarks first, then the sites you visit most.
      const tiles = (title, list) => {
        if (!list.length) return;
        app.append(el("h2", { text: title }), el("div", { class: "tiles" }, ...list.map((t) => {
          const a = link(t.url, "", "tile");
          a.title = t.title + "\n" + t.url;
          a.append(letter(t.url, t.title), el("span", { text: t.title || hostOf(t.url) }));
          return a;
        })));
      };
      const favorites = data.bookmarks.slice(0, 12);
      const seen = new Set(favorites.map((b) => b.url));
      tiles("Favorites", favorites);
      tiles("Frequently visited", data.top.filter((t) => !seen.has(t.url)).slice(0, 8));
      app.append(el("p", { class: "note", text: (data.block_ads ? "Ads and trackers" : "Trackers") + " are blocked, background tabs sleep to save memory, and sites without HTTPS are flagged." }));
    },

    history() {
      const list = el("div");
      const clear = el("button", { class: "btn danger", text: "Clear all history", onclick: () => {
        if (confirm("Delete your entire browsing history?")) { send({ cmd: "history_clear" }); data.items = []; draw(""); }
      } });
      app.append(header("History", "Pages you visited. Incognito tabs are never recorded.", el("div", { class: "hgroup" }, filterBox("Search history", draw), clear)), list);
      function draw(q) {
        list.replaceChildren();
        const items = data.items.filter((h) => !q || (h.title || "").toLowerCase().includes(q) || h.url.toLowerCase().includes(q)).slice(0, 1500);
        if (!items.length) { list.append(el("div", { class: "card" }, el("div", { class: "empty", text: q ? "No matches" : "No history yet" }))); return; }
        let day = null, card = null;
        for (const h of items) {
          const d = fmtDay(h.visited);
          if (d !== day) { day = d; list.append(el("h2", { text: d })); card = el("div", { class: "card" }); list.append(card); }
          const row = el("div", { class: "row" },
            el("span", { class: "time", text: fmtTime(h.visited) }),
            letter(h.url, h.title),
            el("div", { class: "main" }, link(h.url, h.title || h.url), el("span", { class: "sub", text: h.url })),
            el("button", { class: "x", title: "Remove from history", onclick: () => {
              send({ cmd: "history_remove", url: h.url });
              data.items = data.items.filter((x) => x.url !== h.url);
              row.remove();
            } }, ICON.close()));
          card.append(row);
        }
      }
      draw("");
    },

    bookmarks() {
      const list = el("div", { class: "card" });
      app.append(header("Bookmarks", "Press Ctrl+D or the star in the address bar to bookmark a page.", filterBox("Search bookmarks", draw)), list);
      function draw(q) {
        list.replaceChildren();
        const items = data.items.filter((b) => !q || (b.title || "").toLowerCase().includes(q) || b.url.toLowerCase().includes(q));
        if (!items.length) { list.append(el("div", { class: "empty", text: q ? "No matches" : "No bookmarks yet" })); return; }
        for (const b of items) {
          const row = el("div", { class: "row" },
            letter(b.url, b.title),
            el("div", { class: "main" }, link(b.url, b.title || b.url), el("span", { class: "sub", text: b.url })),
            el("button", { class: "x", title: "Delete bookmark", onclick: () => {
              send({ cmd: "bookmark_remove", url: b.url });
              data.items = data.items.filter((x) => x.url !== b.url);
              row.remove();
            } }, ICON.close()));
          list.append(row);
        }
      }
      draw("");
    },

    downloads() {
      const list = el("div", { class: "card" });
      // Feather sends the new list once it is cleared.
      const clear = el("button", { class: "btn", text: "Clear list", onclick: () => send({ cmd: "downloads_clear" }) });
      app.append(header("Downloads", "Click a finished download to open it. Files go to your Downloads folder, and nothing opens by itself.", clear), list);
      // Rows are updated in place as downloads move on, so a pointer or focus on one isn't lost.
      const rows = new Map();
      const empty = el("div", { class: "empty", text: "No downloads" });
      function row(d) {
        const r = { name: el("span", { class: "name" }), status: el("span", { class: "status" }), from: el("span"), bar: el("div", { class: "bar", role: "progressbar" }, el("i")), acts: el("div", { class: "acts" }), state: "" };
        // The row but its buttons is one button: a click opens the finished file.
        r.open = el("button", { class: "open", onclick: () => send({ cmd: "download_open", id: d.id }) },
          el("span", { class: "ic", "data-kind": d.kind }, (ICON[d.kind] || ICON.file)()), el("span", { class: "main" }, r.name, r.bar, el("span", { class: "sub", title: d.url }, r.status, r.from)));
        r.el = el("div", { class: "row dl" }, r.open, r.acts);
        return r;
      }
      function update(r, d) {
        const running = d.state === "in_progress", state = d.gone ? "gone" : d.state;
        const day = fmtDay(d.started);
        r.el.dataset.state = state;
        r.name.textContent = d.file || "(unnamed file)";
        r.status.textContent = d.status;
        r.from.textContent = ["", hostOf(d.url), running ? "" : (day === "Today" ? "" : day + ", ") + fmtTime(d.started)].filter((s, i) => !i || s).join(" \u00b7 ");
        r.open.disabled = state !== "done";
        r.open.title = state === "done" ? "Open " + d.file : d.file;
        r.bar.hidden = !running;
        r.bar.classList.toggle("unknown", running && d.percent == null);
        r.bar.firstChild.style.transform = running && d.percent != null ? `scaleX(${(d.percent / 100).toFixed(4)})` : "";
        r.bar.setAttribute("aria-label", d.file);
        if (d.percent != null) r.bar.setAttribute("aria-valuenow", String(Math.floor(d.percent)));
        else r.bar.removeAttribute("aria-valuenow");
        if (r.state === state) return;
        r.state = state;
        const [text, cmd] = running ? ["Cancel", "download_cancel"] : state === "done" ? ["Show in folder", "download_show"] : ["Download again", "download_retry"];
        r.acts.replaceChildren(el("button", { class: "btn", text, "aria-label": text + ": " + d.file, onclick: () => send({ cmd, id: d.id }) }));
      }
      function draw(items) {
        if (!items.length) { list.replaceChildren(empty); rows.clear(); return; }
        empty.remove();
        let prev = null;
        const keep = new Set();
        for (const d of items) {
          let r = rows.get(d.id);
          if (!r) rows.set(d.id, (r = row(d)));
          update(r, d);
          keep.add(d.id);
          const at = prev ? prev.el.nextSibling : list.firstChild;
          if (r.el !== at) list.insertBefore(r.el, at);
          prev = r;
        }
        for (const [id, r] of rows) if (!keep.has(id)) { r.el.remove(); rows.delete(id); }
      }
      draw(data.items);
      // Feather calls this with the new list whenever a download moves on.
      window.featherDownloads = (items) => { if (Array.isArray(items)) draw(items); };
    },

    settings() {
      const s = data.settings;
      const set = (key, value) => { s[key] = value; send({ cmd: "set", key, value }); };
      const toggle = (key, title, desc) => {
        const input = el("input", { type: "checkbox", "aria-label": title, onchange: (e) => set(key, e.target.checked) });
        input.checked = !!s[key];
        return el("div", { class: "set" }, el("div", { class: "label" }, el("div", { text: title }), el("div", { text: desc })),
          el("label", { class: "switch" }, input, el("span")));
      };
      const choice = (key, title, desc, options, numeric) => {
        const sel = el("select", { "aria-label": title, onchange: (e) => set(key, numeric ? Number(e.target.value) : e.target.value) },
          ...options.map(([v, t]) => el("option", { value: String(v), text: t })));
        sel.value = String(s[key]);
        return el("div", { class: "set" }, el("div", { class: "label" }, el("div", { text: title }), el("div", { text: desc })), sel);
      };
      // The sites where you allowed ads, each with a button to block them again.
      const allowedSites = () => (s.ads_allowed || []).map((site) => {
        const row = el("div", { class: "set" }, el("div", { class: "label" }, el("div", { text: site }), el("div", { text: "Ads allowed on this site" })),
          el("button", { class: "btn", text: "Block ads", "aria-label": "Block ads on " + site, onclick: () => { send({ cmd: "set", key: "block_ads_on", value: site }); row.remove(); } }));
        return row;
      });
      app.append(
        header("Settings", "Changes are saved right away."),
        el("h2", { text: "Search and startup" }),
        el("div", { class: "card" },
          choice("search_engine", "Search engine", "Used when you type words in the address bar", [["duckduckgo", "DuckDuckGo (private)"], ["startpage", "Startpage (private)"], ["brave", "Brave Search"], ["google", "Google"], ["bing", "Bing"]]),
          choice("safe_search", "SafeSearch", "Sent with every search from the address bar, so it holds in incognito tabs and after clearing cookies. Google can keep it on where local law requires it, and Bing until you confirm your age", [["engine", "Search engine\u2019s setting"], ["off", "Off"], ["moderate", "Moderate"], ["strict", "Strict"]]),
          toggle("restore_session", "Reopen tabs from last time", "Restored tabs stay unloaded until you click them"),
          toggle("show_bookmarks_bar", "Show bookmarks bar", "Ctrl+Shift+B")),
        el("h2", { text: "Privacy and security" }),
        el("div", { class: "card" },
          toggle("https_first", "Always use secure connections", "Upgrades sites to HTTPS and warns you before loading a site that doesn't support it"),
          choice("tracking_prevention", "Tracking prevention", "Blocks trackers. Strict blocks the most, but also breaks some sign-in buttons such as \u201cContinue with Facebook\u201d", [["strict", "Strict"], ["balanced", "Balanced"], ["basic", "Basic"], ["off", "Off"]]),
          toggle("smartscreen", "Microsoft Defender SmartScreen", "Warns about phishing sites and dangerous downloads"),
          toggle("block_ads", "Block ads", "Blocks ads, video ads and pop-up ads, in incognito tabs too. Reload open pages to see a change. If a site doesn’t work, turn off “Block ads on this site” in the ⋯ menu"),
          ...allowedSites(),
          toggle("block_popups", "Block pop-ups", "Only windows you open by clicking are allowed"),
          el("div", { class: "set" }, el("div", { class: "label" }, el("div", { text: "Clear browsing data" }), el("div", { text: "History, download list, cookies, cache and site data" })),
            el("button", { class: "btn danger", text: "Clear…", onclick: () => send({ cmd: "clear_data" }) }))),
        el("h2", { text: "Memory saver" }),
        el("div", { class: "card" },
          toggle("suspend_background", "Put background tabs to sleep", "Tabs you haven't looked at for 20 seconds stop running and use less memory. Tabs playing music or video, keeping a live connection such as chat or a call, or waiting for a sign-in, stay awake"),
          choice("unload_after_min", "Unload sleeping tabs after", "Frees all of a tab's memory; it reloads when you click it", [[5, "5 minutes"], [10, "10 minutes"], [30, "30 minutes"], [60, "1 hour"], [0, "Never"]], true),
          toggle("compress_on_minimize", "Compress memory when minimized", "Moves Feather's memory into Windows' compressed store while the window is minimized")),
        el("h2", { text: "Data" }),
        el("div", { class: "card" }, el("div", { class: "set" }, el("div", { class: "label" }, el("div", { text: "Profile folder" }), el("div", { class: "mono", text: data.data_dir })))),
      );
    },

    about() {
      const keys = [
        ["New tab / incognito tab", "Ctrl+T / Ctrl+Shift+N"], ["New window / close window", "Ctrl+N / Ctrl+Shift+W"],
        ["Close tab / reopen closed tab", "Ctrl+W / Ctrl+Shift+T"],
        ["Next / previous tab", "Ctrl+Tab / Ctrl+Shift+Tab"], ["Go to tab 1–8 / last tab", "Ctrl+1…8 / Ctrl+9"],
        ["Address bar", "Ctrl+L, Alt+D, F6"], ["Back / forward", "Alt+Left / Alt+Right"], ["Reload", "F5, Ctrl+R"],
        ["Find in page", "Ctrl+F"], ["Zoom in / out / reset", "Ctrl+Plus / Ctrl+Minus / Ctrl+0"], ["Print", "Ctrl+P"],
        ["Bookmark page / bookmarks bar", "Ctrl+D / Ctrl+Shift+B"], ["History / downloads / bookmarks", "Ctrl+H / Ctrl+J / Ctrl+Shift+O"],
        ["Full screen", "F11"], ["Developer tools", "F12, Ctrl+Shift+I"], ["Clear browsing data", "Ctrl+Shift+Delete"],
      ];
      app.append(
        header("Feather " + data.version, "A tiny, private browser written in Rust."),
        el("div", { class: "card" }, el("table", { class: "keys" },
          el("tr", null, el("td", { text: "Web engine" }), el("td", { text: "Microsoft Edge WebView2 (Chromium) " + data.engine })),
          el("tr", null, el("td", { text: "Engine updates" }), el("td", { text: "Automatic security updates from Microsoft" })))),
        el("h2", { text: "How Feather keeps you safe" }),
        el("div", { class: "card" }, el("ul", { class: "points" },
          ...[
            "Every site runs in Chromium's sandbox, each site in its own process.",
            "The ad blocker answers requests to ad networks itself, so they never leave your computer. It also stops pop-up ads.",
            "Tracking prevention blocks trackers (Balanced by default; Strict blocks more).",
            "Microsoft Defender SmartScreen checks for phishing sites and dangerous downloads.",
            "Sites are upgraded to HTTPS; you are warned before any site without it loads.",
            "Websites cannot open Feather's own pages, local files, or apps on your computer.",
            "Pop-ups need a click and open as tabs. Sign-in windows stay linked to their page so the sign-in can finish; links opening a new tab are cut off from the page.",
            "Passwords are never saved by the browser; form autofill is off.",
            "Downloads go only to your Downloads folder and are never opened automatically.",
          ].map((t) => el("li", { text: t })))),
        el("h2", { text: "How Feather saves memory" }),
        el("div", { class: "card" }, el("ul", { class: "points" },
          ...[
            "All tabs share one engine instead of one browser per window.",
            "Background tabs go to sleep after 20 seconds and are unloaded after 10 minutes, unless they're playing sound, keeping a live connection such as chat or a call, or waiting for a sign-in you started.",
            "Tabs restored from last time stay unloaded until you click them.",
            "When minimized, Feather moves its memory into Windows' compressed store.",
            "Blocking trackers and ads also cuts the memory pages use.",
          ].map((t) => el("li", { text: t })))),
        el("h2", { text: "Keyboard shortcuts" }),
        el("div", { class: "card" }, el("table", { class: "keys" }, ...keys.map(([a, b]) => el("tr", null, el("td", { text: a }), el("td", null, ...b.split(" / ").flatMap((k, i) => (i ? [" / ", el("kbd", { text: k })] : [el("kbd", { text: k })]))))))),
        el("h2", { text: "License" }),
        el("div", { class: "card" }, el("div", { class: "license", text: data.license.trim() })),
      );
    },

    insecure() {
      const params = new URLSearchParams(location.search);
      const url = params.get("url") || "";
      const cert = params.get("why") === "cert";
      const ok = /^http:\/\//i.test(url);
      const host = hostOf(url) || url;
      const warn = ICON.warn();
      warn.setAttribute("class", "warn-icon");
      const risk = " If you continue, anyone on your network could see or change what you send and receive, such as passwords, messages or card details.";
      app.append(
        warn,
        el("h1", { text: cert ? "This site's secure connection can't be trusted" : "This site doesn't support a secure connection" }),
        cert
          ? el("p", null, "Feather tried to load ", el("span", { class: "host", text: host }), " over HTTPS, but its security certificate isn't valid. Someone on your network may be pretending to be this site." + risk)
          : el("p", null, "Feather tried to load ", el("span", { class: "host", text: host }), " over HTTPS, but the site doesn't support it." + risk),
        el("div", { class: "actions" },
          el("button", { class: "btn primary", text: "Go back (recommended)", onclick: () => send({ cmd: "go_back" }) }),
          ok ? el("button", { class: "btn", text: "Continue to site (not secure)", onclick: () => send({ cmd: "allow_http", url }) }) : null),
      );
    },
  };

  (pages[page] || (() => {}))();
})();
