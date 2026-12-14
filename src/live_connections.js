// Keeps chat, calls and live feeds connected while their tab is in the background.
// Feather puts a background tab to sleep after 20 seconds, which freezes its scripts. A chat site
// such as Discord can then no longer answer its server's heartbeat, and the server drops it. So
// before a tab sleeps, Feather asks this script whether the page holds a live connection: an open
// WebSocket or server-sent event stream, or a WebRTC call. If it does, the tab stays awake (at the
// engine's low memory target). Nothing is sent anywhere, and the connections work as before.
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
  // Feather's question. Its name is random for each run of Feather; it can't be removed or replaced.
  Object.defineProperty(window, "__FEATHER_LIVE__", { value: () => { prune(); return held.size > 0; } });
})();
