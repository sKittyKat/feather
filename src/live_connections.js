// Keeps chat, calls, live feeds and music going while their tab is in the background.
// Feather puts a background tab to sleep after a while, which freezes its scripts. A chat site
// such as Discord can then no longer answer its server's heartbeat, and the server drops it; a
// YouTube playlist would stop at the end of the song. So before a tab sleeps, Feather asks this
// script whether the page is busy: it holds a live connection (an open WebSocket or server-sent
// event stream, or a WebRTC call), or it is playing sound or video that isn't muted, even in a
// silent moment (between two videos, an ad starting, buffering), or you typed into it in the last
// few minutes (a sign-in waiting for the code from your email or phone, a half-written message).
// If so, the tab stays awake. Nothing is sent anywhere, and the connections and players work as before.
// Runs in the top frame only; connections opened inside a web worker aren't seen.
(() => {
  const held = new Set(); // [connection, isOpen]
  const watched = new Map(); // original constructor -> its watched stand-in
  const prune = () => {
    for (const entry of held) {
      let open = false;
      try { open = entry[1](entry[0]); } catch {}
      if (!open) held.delete(entry);
    }
  };
  const watch = (name, isOpen) => {
    const Original = window[name];
    if (typeof Original !== "function") return;
    // Two names for one constructor (webkitRTCPeerConnection is RTCPeerConnection) share one stand-in.
    if (watched.has(Original)) {
      Object.defineProperty(window, name, { value: watched.get(Original), configurable: true, writable: true, enumerable: false });
      return;
    }
    const Watched = new Proxy(Original, {
      construct(target, args, newTarget) {
        const connection = Reflect.construct(target, args, newTarget);
        prune();
        held.add([connection, isOpen]);
        return connection;
      },
    });
    watched.set(Original, Watched);
    // `connection.constructor === WebSocket` stays true for pages that check it.
    try {
      Object.defineProperty(Original.prototype, "constructor", { value: Watched, configurable: true, writable: true, enumerable: false });
    } catch {}
    Object.defineProperty(window, name, { value: Watched, configurable: true, writable: true, enumerable: false });
  };
  watch("WebSocket", (ws) => ws.readyState <= 1); // connecting or open
  watch("EventSource", (es) => es.readyState <= 1);
  // Only a call that is connecting or connected: sites also create unconnected ones to probe the network.
  const inCall = (pc) => pc.connectionState === "connecting" || pc.connectionState === "connected";
  watch("RTCPeerConnection", inCall);
  watch("webkitRTCPeerConnection", inCall);
  // Media playing, or loading its next part, with its sound on. Muted videos don't count: sites play
  // those as moving backgrounds.
  const playing = () => {
    for (const m of document.querySelectorAll("video, audio")) {
      if (!m.paused && !m.ended && !m.muted && m.volume > 0) return true;
    }
    return false;
  };
  // Typing by you (not by the page's own scripts) into a field, text box or editor.
  let typed = -Infinity;
  addEventListener("input", (e) => { if (e.isTrusted) typed = performance.now(); }, { capture: true, passive: true });
  const typedLately = () => performance.now() - typed < 5 * 60 * 1000;
  // Feather's question. Its name is random for each run of Feather; it can't be removed or replaced.
  Object.defineProperty(window, "__FEATHER_LIVE__", { value: () => { prune(); return held.size > 0 || playing() || typedLately(); } });
})();
