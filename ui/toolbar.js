// Feather toolbar. Talks to the Rust side through window.ipc; every piece of text that comes
// from a web page (titles, addresses) is inserted with textContent, never as HTML.
"use strict";
(() => {
  const $ = (id) => document.getElementById(id);
  const send = (msg) => window.ipc.postMessage(JSON.stringify(msg));
  const icon = (name) => $("t-" + name).content.firstElementChild.cloneNode(true);
  const el = (tag, cls, text) => {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  };

  const address = $("address");
  const omni = $("omni");
  const dropdown = $("dropdown");
  const toast = $("toast");
  let state = null;
  let editing = false;
  let suggestions = [];
  let selected = -1;
  let toastTimer = 0;
  let extraSent = 0;

  // Small tinted letter instead of fetching favicons (no extra requests, no tracking).
  const COLORS = ["#0a84ff", "#30b14e", "#ff453a", "#bf5af2", "#ff9f0a", "#32ade6", "#ff375f", "#8e8e93"];
  function hostOf(url) {
    try { return new URL(url).hostname.replace(/^www\./, ""); } catch { return ""; }
  }
  function letterBadge(cls, url, title) {
    const host = hostOf(url);
    const label = (host || title || "?").trim();
    const b = el("span", cls, label ? label[0].toUpperCase() : "?");
    let h = 0;
    for (const c of host || label) h = (h * 31 + c.charCodeAt(0)) >>> 0;
    const color = COLORS[h % COLORS.length];
    b.style.color = color;
    b.style.background = color + "29";
    return b;
  }

  // What the address field shows while you are not editing it: just the site, like Safari.
  // Showing the real host (punycode for look-alike letters) makes fake addresses easier to spot.
  function idleText(s) {
    if (s.security === "https" || s.security === "http") {
      try { return new URL(s.url).host.replace(/^www\./, "") || s.url; } catch { return s.url; }
    }
    if (s.url.startsWith("file:")) {
      try {
        const path = new URL(s.url).pathname;
        return decodeURIComponent(path.slice(path.lastIndexOf("/") + 1)) || s.url;
      } catch { return s.url; }
    }
    return s.url;
  }
  function showAddress() {
    if (!state || editing) return;
    const focused = document.activeElement === address;
    const value = focused ? state.url : idleText(state);
    if (address.value !== value) {
      address.value = value;
      if (focused) address.select();
    }
    address.title = state.url;
  }

  // ---------- state from Rust ----------
  function render(s) {
    state = s;
    document.body.classList.toggle("incognito", !!s.incognito);
    document.body.classList.toggle("has-bookmarks", Array.isArray(s.bookmarksBar));
    document.body.classList.toggle("single", s.tabs.length <= 1);
    renderTabs(s);
    $("back").disabled = !s.canBack;
    $("forward").disabled = !s.canForward;
    const reload = $("reload");
    reload.classList.toggle("loading", !!s.loading);
    reload.title = s.loading ? "Stop (Esc)" : "Reload (F5)";
    reload.setAttribute("aria-label", s.loading ? "Stop" : "Reload");
    omni.classList.toggle("loading", !!s.loading);
    showAddress();
    renderBadge(s);
    const star = $("star");
    star.hidden = !s.canBookmark;
    star.classList.toggle("on", !!s.bookmarked);
    star.title = s.bookmarked ? "Remove bookmark (Ctrl+D)" : "Bookmark this page (Ctrl+D)";
    const tab = s.tabs.find((t) => t.id === s.active);
    const sound = $("sound");
    sound.hidden = !(tab && (tab.audio || tab.muted));
    sound.classList.toggle("muted", !!(tab && tab.muted));
    sound.title = tab && tab.muted ? "Unmute this tab" : "Mute this tab";
    sound.setAttribute("aria-label", sound.title);
    $("ram-text").textContent = s.ram ? Math.round(s.ram / 1048576) + " MB" : "–";
    renderBookmarks(s.bookmarksBar);
    syncExtra(true);
  }

  function renderBadge(s) {
    const badge = $("badge");
    badge.replaceChildren();
    badge.className = "badge";
    badge.title = "";
    if (s.incognito && s.security === "internal") {
      badge.classList.add("incog");
      badge.append(icon("incognito"), el("span", null, "Incognito"));
      badge.title = "Incognito: history, cookies and site data from these tabs are not kept";
      return;
    }
    switch (s.security) {
      case "https":
        badge.append(icon("lock"));
        badge.title = "Connection is secure (HTTPS)";
        break;
      case "http":
        badge.classList.add("http");
        badge.append(icon("warn"), el("span", null, "Not secure"));
        badge.title = "This site does not use a secure connection. Don't enter passwords or card details.";
        break;
      case "internal":
        if (s.url) { badge.append(icon("feather")); badge.title = "Feather page"; }
        break;
      default:
        if (s.url.startsWith("file:")) { badge.append(icon("file")); badge.title = "File on your computer"; }
    }
  }

  function renderTabs(s) {
    const box = $("tabs");
    box.replaceChildren();
    const narrow = s.tabs.length > 1 && (document.body.clientWidth - 16) / s.tabs.length < 96;
    for (const t of s.tabs) {
      const tab = el("div", "tab");
      tab.setAttribute("role", "tab");
      tab.setAttribute("aria-selected", String(t.id === s.active));
      if (t.id === s.active) tab.classList.add("active");
      if (t.asleep) tab.classList.add("asleep");
      if (narrow) tab.classList.add("narrow");
      tab.title = t.title + (t.asleep ? " (sleeping to save memory)" : "");

      const close = el("button", "close");
      close.title = "Close tab (Ctrl+W)";
      close.setAttribute("aria-label", "Close tab");
      close.append(icon("close"));
      close.addEventListener("click", (e) => { e.stopPropagation(); send({ cmd: "close", id: t.id }); });
      close.addEventListener("mousedown", (e) => e.stopPropagation());
      tab.append(close);

      if (t.loading) tab.append(el("span", "spinner"));
      else if (t.incognito) { const f = el("span", "fav"); f.append(icon("incognito")); tab.append(f); }
      else if (t.internal) { const f = el("span", "fav"); f.append(icon("feather")); tab.append(f); }
      else tab.append(letterBadge("fav", "", t.title));

      tab.append(el("span", "title", t.title));
      if (t.audio || t.muted) {
        const snd = el("button", "sound");
        snd.title = t.muted ? "Unmute tab" : "Mute tab";
        snd.setAttribute("aria-label", snd.title);
        snd.append(icon(t.muted ? "muted" : "sound"));
        snd.addEventListener("click", (e) => { e.stopPropagation(); send({ cmd: "mute", id: t.id }); });
        snd.addEventListener("mousedown", (e) => e.stopPropagation());
        tab.append(snd);
      } else if (t.asleep && t.id !== s.active) {
        const z = el("span", "sleep");
        z.append(icon("moon"));
        tab.append(z);
      }

      tab.addEventListener("mousedown", (e) => { if (e.button === 0) send({ cmd: "select", id: t.id }); });
      tab.addEventListener("auxclick", (e) => { if (e.button === 1) send({ cmd: "close", id: t.id }); });
      box.append(tab);
    }
  }

  function renderBookmarks(list) {
    const bar = $("bookmarks");
    bar.replaceChildren();
    if (!Array.isArray(list)) return;
    for (const b of list) {
      const btn = el("button", null, b.title || hostOf(b.url) || b.url);
      btn.title = b.title + "\n" + b.url;
      btn.addEventListener("click", (e) => send({ cmd: "open", url: b.url, new_tab: e.ctrlKey }));
      btn.addEventListener("auxclick", (e) => { if (e.button === 1) send({ cmd: "open", url: b.url, new_tab: true }); });
      bar.append(btn);
    }
  }

  // ---------- room below the toolbar for suggestions and notes ----------
  // Rust makes this view taller by the height asked for here, over the top of the page.
  function syncExtra(force) {
    let top = $("chrome").getBoundingClientRect().bottom;
    let extra = 0;
    if (!dropdown.hidden) {
      dropdown.style.top = top + "px";
      extra += dropdown.offsetHeight;
    }
    if (!toast.hidden) {
      toast.style.top = (top + extra) + "px";
      extra += toast.offsetHeight;
    }
    if (extra !== extraSent || (force && extra > 0)) {
      extraSent = extra;
      send({ cmd: "dropdown", height: extra });
    }
  }

  // ---------- window buttons ----------
  const win = (action, dir) => send({ cmd: "window", action, dir: dir || "" });
  $("w-close").addEventListener("click", () => win("close"));
  $("w-min").addEventListener("click", () => win("minimize"));
  $("w-zoom").addEventListener("click", () => win("zoom"));
  // The toolbar covers the window's top edge; dragging there resizes the window.
  for (const g of $("grip").children) {
    g.addEventListener("mousedown", (e) => { if (e.button === 0) { e.preventDefault(); win("resize", g.dataset.dir); } });
  }

  // ---------- address bar ----------
  function showDropdown(items) {
    suggestions = items;
    selected = items.length ? 0 : -1;
    const list = dropdown.firstElementChild;
    list.replaceChildren();
    if (!items.length || document.activeElement !== address) {
      hideDropdown();
      return;
    }
    items.forEach((s, i) => {
      const row = el("div", "sug" + (i === selected ? " sel" : ""));
      row.setAttribute("role", "option");
      row.append(icon(s.kind === "history" ? "clock" : s.kind === "bookmark" ? "star" : "search"));
      row.append(el("span", "t", s.title));
      if (s.url && s.kind !== "search") row.append(el("span", "u", s.url));
      row.addEventListener("mousedown", (e) => { e.preventDefault(); choose(i, e.ctrlKey); });
      list.append(row);
    });
    const field = omni.getBoundingClientRect();
    const width = Math.min(Math.max(360, field.width), window.innerWidth - 8);
    list.style.width = width + "px";
    list.style.marginLeft = Math.max(4, Math.min(field.left, window.innerWidth - width - 4)) + "px";
    dropdown.hidden = false;
    syncExtra();
  }

  function hideDropdown() {
    if (!dropdown.hidden) {
      dropdown.hidden = true;
      syncExtra();
    }
    suggestions = [];
    selected = -1;
  }

  function highlight() {
    [...dropdown.firstElementChild.children].forEach((row, i) => row.classList.toggle("sel", i === selected));
  }

  function choose(i, newTab) {
    const s = suggestions[i];
    hideDropdown();
    editing = false;
    if (!s) return;
    if (s.kind === "search") send({ cmd: "navigate", text: s.text });
    else send({ cmd: "open", url: s.url, new_tab: !!newTab });
    address.blur();
  }

  address.addEventListener("focus", () => {
    if (state && !editing) address.value = state.url;
    address.select();
  });
  address.addEventListener("blur", () => {
    editing = false;
    hideDropdown();
    showAddress();
  });
  // Clicking into the page moves focus to another web view, which blurs this window but not the
  // input. Close the suggestions, and let go of the address bar unless the user typed in it.
  window.addEventListener("blur", () => {
    hideDropdown();
    if (document.activeElement === address && !editing) address.blur();
  });
  address.addEventListener("input", () => {
    editing = true;
    const text = address.value;
    if (!text.trim()) { hideDropdown(); return; }
    send({ cmd: "suggest", text });
  });
  address.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      if (!suggestions.length) return;
      e.preventDefault();
      selected = (selected + (e.key === "ArrowDown" ? 1 : -1) + suggestions.length) % suggestions.length;
      highlight();
      const s = suggestions[selected];
      if (s && s.kind !== "search") address.value = s.url;
      else if (s) address.value = s.text;
    } else if (e.key === "Enter") {
      e.preventDefault();
      const text = address.value.trim();
      if (!text) return;
      if (selected > 0 && suggestions[selected]) { choose(selected, e.ctrlKey); return; }
      hideDropdown();
      editing = false;
      send({ cmd: "navigate", text });
      address.blur();
    } else if (e.key === "Escape") {
      e.preventDefault();
      if (!dropdown.hidden) { hideDropdown(); return; }
      editing = false;
      address.blur();
      send({ cmd: "run", name: "focus_page" });
    }
  });

  // ---------- buttons ----------
  const run = (name) => send({ cmd: "run", name });
  $("newtab").addEventListener("click", () => run("new_tab"));
  $("back").addEventListener("click", () => run("back"));
  $("forward").addEventListener("click", () => run("forward"));
  $("reload").addEventListener("click", () => run(state && state.loading ? "stop" : "reload"));
  $("star").addEventListener("click", () => run("bookmark"));
  $("sound").addEventListener("click", () => { if (state) send({ cmd: "mute", id: state.active }); });
  $("menu").addEventListener("click", () => {
    const r = $("menu").getBoundingClientRect();
    send({ cmd: "menu", x: r.right - 260, y: r.bottom + 2 });
  });
  $("ram").addEventListener("click", () => run("settings"));
  window.addEventListener("resize", () => { if (state) renderTabs(state); });

  // Shortcuts while the toolbar itself has keyboard focus (web pages are handled natively).
  document.addEventListener("keydown", (e) => {
    const k = e.key.length === 1 ? e.key.toLowerCase() : e.key;
    const c = e.ctrlKey, s = e.shiftKey, a = e.altKey;
    let cmd = null;
    if (c && s && k === "t") cmd = "reopen_tab";
    else if (c && s && k === "n") cmd = "new_incognito";
    else if (c && s && k === "b") cmd = "toggle_bookmarks_bar";
    else if (c && s && k === "o") cmd = "bookmarks";
    else if (c && s && k === "Delete") cmd = "clear_data";
    else if (c && s && k === "i") cmd = "devtools";
    else if (c && k === "Tab") cmd = s ? "prev_tab" : "next_tab";
    else if (c && k === "PageDown") cmd = "next_tab";
    else if (c && k === "PageUp") cmd = "prev_tab";
    else if (c && !s && (k === "t" || k === "n")) cmd = "new_tab";
    else if (c && !s && (k === "w" || k === "F4")) cmd = "close_tab";
    else if ((c && k === "l") || (a && k === "d") || k === "F6") cmd = "focus_address";
    else if (c && !s && k === "d") cmd = "bookmark";
    else if (c && !s && k === "h") cmd = "history";
    else if (c && !s && k === "j") cmd = "downloads";
    else if (c && !s && k === "f") cmd = "find";
    else if (c && !s && k === "p") cmd = "print";
    else if (c && (k === "=" || k === "+")) cmd = "zoom_in";
    else if (c && k === "-") cmd = "zoom_out";
    else if (c && k === "0") cmd = "zoom_reset";
    else if ((c && k === "r") || k === "F5") cmd = "reload";
    else if (a && k === "ArrowLeft") cmd = "back";
    else if (a && k === "ArrowRight") cmd = "forward";
    else if (a && k === "Home") cmd = "home";
    else if (k === "F11") cmd = "fullscreen";
    else if (k === "F12") cmd = "devtools";
    else if (c && /^[1-9]$/.test(k)) cmd = k === "9" ? "tab_last" : "tab_" + k;
    // Like Chrome: Ctrl+L / Alt+D / F6 select the whole address, also when it already has focus.
    if (cmd === "focus_address") { e.preventDefault(); address.focus(); address.select(); return; }
    if (cmd) { e.preventDefault(); run(cmd); }
  });
  document.addEventListener("contextmenu", (e) => { if (e.target !== address) e.preventDefault(); });

  // ---------- API used by Rust ----------
  window.feather = Object.freeze({
    state: (s) => render(s),
    focusAddress: () => { address.focus(); address.select(); },
    suggest: (text, list) => {
      if (!editing || address.value !== text) return;
      const items = [{ kind: "search", title: text, text }];
      for (const s of list) items.push({ kind: s.kind, title: s.title || s.url, url: s.url });
      showDropdown(items.slice(0, 7));
    },
    toast: (msg) => {
      toast.textContent = msg;
      toast.hidden = false;
      syncExtra();
      clearTimeout(toastTimer);
      toastTimer = setTimeout(() => { toast.hidden = true; syncExtra(); }, 3200);
    },
    // Whether the window is maximized and in front, for the window buttons.
    frame: (maximized, active) => {
      document.body.classList.toggle("maximized", !!maximized);
      document.body.classList.toggle("inactive", !active);
      const zoom = $("w-zoom");
      zoom.title = maximized ? "Restore" : "Maximize";
      zoom.setAttribute("aria-label", maximized ? "Restore window" : "Maximize window");
    },
    // Full-screen notice (Feather resizes this view to a small bar over the page meanwhile).
    notice: (msg) => {
      $("notice").textContent = msg || "";
      document.body.classList.toggle("notice", !!msg);
    },
  });

  send({ cmd: "ready" });
})();
