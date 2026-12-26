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
    // A tab being dragged keeps its place on screen: the tabs are redrawn when it is let go.
    if (drag) tabsLater = true;
    else renderTabs(s);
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
      close.addEventListener("pointerdown", (e) => e.stopPropagation());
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
        snd.addEventListener("pointerdown", (e) => e.stopPropagation());
        tab.append(snd);
      } else if (t.asleep && t.id !== s.active) {
        const z = el("span", "sleep");
        z.append(icon("moon"));
        tab.append(z);
      }

      tab.addEventListener("pointerdown", (e) => startDrag(e, tab, t.id));
      tab.addEventListener("auxclick", (e) => { if (e.button === 1) send({ cmd: "close", id: t.id }); });
      tab.addEventListener("contextmenu", (e) => {
        e.preventDefault();
        send({ cmd: "tab_menu", id: t.id, x: e.clientX, y: e.clientY });
      });
      box.append(tab);
    }
  }

  // ---------- dragging tabs ----------
  // Drag a tab along the strip to put it somewhere else. Pull it out of the strip (down into the
  // page, up, or past the window's edge) and it moves into a new window that hangs from the
  // pointer. Feather takes over from there: let go over another window's toolbar to move the tab
  // there, anywhere else to keep it in its own window, or press Esc to put it back.
  const PULL_OUT = 30; // pixels beyond the strip before a tab comes out
  const calm = matchMedia("(prefers-reduced-motion: reduce)");
  let drag = null;
  let tabsLater = false;

  function startDrag(e, tab, id) {
    if (e.button !== 0 || drag) return;
    send({ cmd: "select", id });
    for (const other of $("tabs").children) other.classList.toggle("active", other === tab);
    drag = { id, tab, pointer: e.pointerId, x0: e.clientX, y0: e.clientY, shift: 0, moved: false };
    tab.setPointerCapture(e.pointerId);
  }

  // The tab the dragged one passed slides into its new place instead of jumping there.
  function slide(el, fromLeft) {
    if (calm.matches) return;
    const dx = fromLeft - el.getBoundingClientRect().left;
    if (dx) el.animate([{ transform: `translateX(${dx}px)` }, { transform: "none" }], { duration: 160, easing: "cubic-bezier(.2,.8,.2,1)" });
  }

  function moveDrag(e) {
    if (!drag || e.pointerId !== drag.pointer) return;
    const dx = e.clientX - drag.x0, dy = e.clientY - drag.y0;
    if (!drag.moved) {
      if (Math.hypot(dx, dy) < 5) return;
      drag.moved = true;
      drag.tab.classList.add("dragging");
    }
    const box = $("tabs"), el = drag.tab;
    const strip = $("strip").getBoundingClientRect();
    const out = e.clientY > strip.bottom + PULL_OUT || e.clientY < strip.top - PULL_OUT ||
      e.clientX < -PULL_OUT || e.clientX > innerWidth + PULL_OUT;
    if (out && box.children.length > 1) {
      const id = drag.id;
      endDrag(null);
      send({ cmd: "detach", id, x: e.clientX });
      return;
    }
    // Follow the pointer along the strip, without leaving it.
    const r = el.getBoundingClientRect(), b = box.getBoundingClientRect();
    const home = r.left - drag.shift;
    drag.shift = Math.max(b.left - home, Math.min(b.right - home - r.width, dx));
    el.style.transform = `translateX(${drag.shift}px)`;
    // Past the middle of a neighbour: swap places with it.
    const mid = home + drag.shift + r.width / 2;
    const next = el.nextElementSibling, prev = el.previousElementSibling;
    const middle = (n) => { const nr = n.getBoundingClientRect(); return nr.left + nr.width / 2; };
    if (next && mid > middle(next)) {
      const from = next.getBoundingClientRect().left, step = next.getBoundingClientRect().width + 1;
      box.insertBefore(next, el);
      drag.x0 += step;
      drag.shift -= step;
      el.style.transform = `translateX(${drag.shift}px)`;
      slide(next, from);
    } else if (prev && mid < middle(prev)) {
      const from = prev.getBoundingClientRect().left, step = prev.getBoundingClientRect().width + 1;
      box.insertBefore(el, prev);
      drag.x0 -= step;
      drag.shift += step;
      el.style.transform = `translateX(${drag.shift}px)`;
      slide(prev, from);
    }
  }

  // e: the pointer was let go (the new order is sent); null: the tab was pulled out; "cancel".
  function endDrag(e) {
    if (!drag || (e && e !== "cancel" && e.pointerId !== drag.pointer)) return;
    const d = drag;
    drag = null;
    d.tab.classList.remove("dragging");
    d.tab.style.transform = "";
    if (d.tab.hasPointerCapture(d.pointer)) d.tab.releasePointerCapture(d.pointer);
    if (e && e !== "cancel" && d.moved) send({ cmd: "move_tab", id: d.id, index: [...$("tabs").children].indexOf(d.tab) });
    if (tabsLater || e === "cancel") { tabsLater = false; if (state) renderTabs(state); }
  }
  document.addEventListener("pointermove", moveDrag);
  document.addEventListener("pointerup", endDrag);
  document.addEventListener("pointercancel", (e) => { if (drag && e.pointerId === drag.pointer) endDrag("cancel"); });

  // ---------- a tab carried over this window from another one ----------
  // Where it would land: before the first tab whose middle is right of the pointer. A window with
  // one tab shows no strip, so the tab goes at the end and the address bar lights up instead.
  function dropSlot(x) {
    const tabs = [...$("tabs").children];
    if (document.body.classList.contains("single") || !tabs.length) return { index: tabs.length };
    let i = tabs.findIndex((t) => { const r = t.getBoundingClientRect(); return x < r.left + r.width / 2; });
    if (i < 0) i = tabs.length;
    const r = (tabs[i] || tabs[tabs.length - 1]).getBoundingClientRect();
    return { index: i, at: tabs[i] ? r.left - 1 : r.right, top: r.top, height: r.height };
  }
  function dropHint(x) {
    const on = typeof x === "number";
    document.body.classList.toggle("drop-target", on);
    const caret = $("drop-caret");
    const slot = on ? dropSlot(x) : null;
    caret.hidden = !slot || slot.at == null;
    if (!caret.hidden) {
      caret.style.left = (slot.at - 1) + "px";
      caret.style.top = slot.top + "px";
      caret.style.height = slot.height + "px";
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

  // ---------- downloads ----------
  // The button shows up with the first download of this run. While files download it is a ring
  // that fills up; when one ends while the panel is closed, a dot says so until you look.
  const dl = $("dl");
  const dlPanel = $("dl-panel");
  const dlBox = dlPanel.firstElementChild;
  const dlList = dlPanel.querySelector(".list");
  const dlRows = new Map();
  let downloads = [];
  let dlNews = ""; // "", "done" or "failed"

  function renderDownloads(items) {
    for (const d of items) {
      const before = downloads.find((o) => o.id === d.id);
      if (before && before.state === "in_progress" && d.state !== "in_progress" && dlPanel.hidden) {
        dlNews = d.state === "done" && dlNews !== "failed" ? "done" : "failed";
      }
    }
    downloads = items;
    dl.hidden = !items.length;
    if (!items.length && !dlPanel.hidden) closeDownloads(false);
    const running = items.filter((d) => d.state === "in_progress");
    const known = running.length > 0 && running.every((d) => d.percent != null);
    const percent = known ? running.reduce((sum, d) => sum + d.percent, 0) / running.length : 0;
    dl.classList.toggle("running", running.length > 0);
    dl.classList.toggle("unknown", running.length > 0 && !known);
    dl.querySelector(".arc").style.strokeDashoffset = String(100 - percent);
    dl.classList.toggle("new", dlNews === "done");
    dl.classList.toggle("failed", dlNews === "failed");
    let label = "Downloads";
    if (running.length) {
      label = `Downloading ${running.length === 1 ? running[0].file : running.length + " files"}` + (known ? `, ${Math.floor(percent)}%` : "");
    } else if (dlNews === "failed") {
      label = "Downloads: one didn't finish";
    } else if (dlNews === "done") {
      label = "Downloads: finished";
    }
    dl.title = label;
    dl.setAttribute("aria-label", label);
    if (!dlPanel.hidden) drawDownloads();
  }

  function downloadRow(d) {
    // The whole row but its button is one button: a click opens the finished file.
    const r = { el: el("div", "dl-row"), open: el("button", "open"), name: el("span", "name"), bar: el("div", "bar"), sub: el("span", "sub"), acts: el("div", "acts"), state: "" };
    const ic = el("span", "ic");
    ic.dataset.kind = d.kind;
    ic.append(icon(d.kind || "file"));
    r.bar.append(el("i"));
    const main = el("span", "main");
    main.append(r.name, r.bar, r.sub);
    r.open.append(ic, main);
    r.open.addEventListener("click", () => { send({ cmd: "download_open", id: d.id }); closeDownloads(false); });
    r.el.append(r.open, r.acts);
    return r;
  }

  function updateRow(r, d) {
    const state = d.gone ? "gone" : d.state;
    r.el.dataset.state = state;
    r.name.textContent = d.file || "(unnamed file)";
    r.open.disabled = state !== "done";
    r.open.title = state === "done" ? `Open ${d.file}` : d.file;
    r.sub.textContent = d.status;
    const running = d.state === "in_progress";
    r.bar.hidden = !running;
    r.bar.classList.toggle("unknown", running && d.percent == null);
    r.bar.firstChild.style.transform = running && d.percent != null ? `scaleX(${(d.percent / 100).toFixed(4)})` : "";
    r.bar.setAttribute("role", "progressbar");
    r.bar.setAttribute("aria-label", d.file);
    if (d.percent != null) r.bar.setAttribute("aria-valuenow", String(Math.floor(d.percent)));
    else r.bar.removeAttribute("aria-valuenow");
    if (r.state === state) return;
    r.state = state;
    const [what, cmd, pic] = running ? ["Cancel download", "download_cancel", "close"]
      : state === "done" ? ["Show in folder", "download_show", "folder"]
      : ["Download again", "download_retry", "retry"];
    const b = el("button", "icon small act");
    b.title = what;
    b.setAttribute("aria-label", `${what}: ${d.file}`);
    b.append(icon(pic));
    b.addEventListener("click", () => send({ cmd, id: d.id }));
    r.acts.replaceChildren(b);
  }

  // Rows are updated in place, so a pointer or keyboard focus on one isn't lost every half second.
  function drawDownloads() {
    let prev = null;
    const keep = new Set();
    for (const d of downloads) {
      let r = dlRows.get(d.id);
      if (!r) dlRows.set(d.id, (r = downloadRow(d)));
      updateRow(r, d);
      keep.add(d.id);
      const at = prev ? prev.el.nextSibling : dlList.firstChild;
      if (r.el !== at) dlList.insertBefore(r.el, at);
      prev = r;
    }
    for (const [id, r] of dlRows) {
      if (!keep.has(id)) { r.el.remove(); dlRows.delete(id); }
    }
    syncExtra();
  }

  function openDownloads() {
    hideDropdown();
    dlNews = "";
    dlPanel.hidden = false;
    document.documentElement.classList.add("see-through");
    dl.setAttribute("aria-expanded", "true");
    // Under the button, its right edge lined up with the button's.
    const right = dl.getBoundingClientRect().right;
    dlBox.style.marginLeft = Math.max(4, Math.min(right - dlBox.offsetWidth, innerWidth - dlBox.offsetWidth - 4)) + "px";
    renderDownloads(downloads);
    send({ cmd: "downloads_look" });
  }

  function closeDownloads(refocus) {
    if (dlPanel.hidden) return;
    dlPanel.hidden = true;
    document.documentElement.classList.remove("see-through");
    dl.setAttribute("aria-expanded", "false");
    if (refocus) dl.focus();
    syncExtra();
  }

  dl.addEventListener("click", () => (dlPanel.hidden ? openDownloads() : closeDownloads(false)));
  $("dl-all").addEventListener("click", () => { closeDownloads(false); run("downloads"); });
  dlPanel.addEventListener("keydown", (e) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); closeDownloads(true); } });
  document.addEventListener("pointerdown", (e) => { if (!dlPanel.hidden && !dlBox.contains(e.target) && !dl.contains(e.target)) closeDownloads(false); });

  // ---------- room below the toolbar for suggestions, the downloads panel and notes ----------
  // Rust makes this view taller by the height asked for here, over the top of the page.
  function syncExtra(force) {
    let top = $("chrome").getBoundingClientRect().bottom;
    let extra = 0;
    if (!dropdown.hidden) {
      dropdown.style.top = top + "px";
      extra += dropdown.offsetHeight;
    }
    if (!dlPanel.hidden) {
      dlPanel.style.top = (top + extra) + "px";
      extra += dlPanel.offsetHeight;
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
  // Empty space in the tab strip, toolbar and bookmarks bar is the title bar (--region in the CSS).
  // The window moves once a press there starts to move, so a double-click still reaches here.
  const titleBar = (e) => e.target instanceof Element && getComputedStyle(e.target).getPropertyValue("--region").trim() === "drag";
  let press = null;
  document.addEventListener("mousedown", (e) => {
    press = null;
    if (e.button !== 0 || !titleBar(e)) return;
    e.preventDefault(); // like a title bar: no focus change, no text selection
    if (e.detail === 2) win("zoom");
    else press = { x: e.screenX, y: e.screenY };
  });
  document.addEventListener("mousemove", (e) => {
    if (!press) return;
    if (!(e.buttons & 1)) press = null;
    else if (Math.abs(e.screenX - press.x) > 2 || Math.abs(e.screenY - press.y) > 2) {
      press = null;
      win("move");
    }
  });
  document.addEventListener("mouseup", () => { press = null; });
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
  // input. Close the suggestions and the downloads panel, and let go of the address bar unless
  // the user typed in it.
  window.addEventListener("blur", () => {
    hideDropdown();
    closeDownloads(false);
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
  window.addEventListener("resize", () => { if (state && !drag) renderTabs(state); });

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
    else if (c && s && k === "w") cmd = "close_window";
    else if (c && !s && k === "t") cmd = "new_tab";
    else if (c && !s && k === "n") cmd = "new_window";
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
  document.addEventListener("contextmenu", (e) => {
    if (e.target === address) return;
    e.preventDefault();
    if (titleBar(e)) win("menu");
  });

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
    downloads: (items) => renderDownloads(Array.isArray(items) ? items : []),
    // A download started or ended: the panel, when open, already shows it.
    downloadToast: (msg) => { if (dlPanel.hidden) window.feather.toast(msg); },
    // With a button, the note stays longer, and pressing it sends `cmd` to Feather.
    toast: (msg, button, cmd) => {
      const hide = () => { toast.hidden = true; syncExtra(); };
      toast.textContent = msg;
      if (button) {
        const b = document.createElement("button");
        b.textContent = button;
        b.addEventListener("click", () => { clearTimeout(toastTimer); hide(); send({ cmd }); });
        toast.append(b);
      }
      toast.hidden = false;
      syncExtra();
      clearTimeout(toastTimer);
      toastTimer = setTimeout(hide, button ? 6000 : 3200);
    },
    // Whether the window is maximized and in front, for the window buttons.
    frame: (maximized, active) => {
      document.body.classList.toggle("maximized", !!maximized);
      document.body.classList.toggle("inactive", !active);
      const zoom = $("w-zoom");
      zoom.title = maximized ? "Restore" : "Maximize";
      zoom.setAttribute("aria-label", maximized ? "Restore window" : "Maximize window");
    },
    // A tab from another window is carried over this one (x: pointer position), or left (null).
    dropHint: (x) => dropHint(x),
    // It was let go at x: where it goes among this window's tabs.
    dropIndex: (x) => { const i = dropSlot(x).index; dropHint(null); return i; },
    // Full-screen notice (Feather resizes this view to a small bar over the page meanwhile).
    notice: (msg) => {
      $("notice").textContent = msg || "";
      document.body.classList.toggle("notice", !!msg);
    },
  });

  send({ cmd: "ready" });
})();
