// Stands in for Google Publisher Tags. It behaves as the real one does when no ad was sold:
// every slot is reported back as rendered and empty.
(() => {
  const old = window.googletag || {};
  if (old.apiReady) return;
  const noop = () => {};
  const self = function () { return this; };
  const none = () => null;
  const list = () => [];
  const listeners = new Map();
  const slots = [];
  const make = (extra) => new Proxy(extra, { get: (t, k) => (k in t || typeof k === "symbol" || k === "then" ? t[k] : /^(get.*s|get.*Keys)$/.test(k) ? list : /^get/.test(k) ? none : self) });
  const service = (name) => {
    const s = make({
      getName: () => name,
      getSlots: () => slots.slice(),
      isInitialLoadDisabled: () => false,
      addEventListener(type, f) { if (typeof f === "function") listeners.set(type, [...(listeners.get(type) || []), f]); return s; },
      removeEventListener(type, f) { listeners.set(type, (listeners.get(type) || []).filter((x) => x !== f)); return true; },
      refresh(which) { (which || slots).forEach(render); },
    });
    return s;
  };
  const pubads = service("publisher_ads"), companion = service("companion_ads"), content = service("content");
  const fire = (type, slot, more) => {
    for (const f of listeners.get(type) || []) try { f({ serviceName: "publisher_ads", slot, ...more }); } catch (e) { setTimeout(() => { throw e; }); }
  };
  const render = (slot) => setTimeout(() => {
    fire("slotRequested", slot);
    fire("slotResponseReceived", slot);
    fire("slotRenderEnded", slot, { isEmpty: true, size: null, advertiserId: null, campaignId: null, creativeId: null, lineItemId: null });
  }, 40);
  const define = (path, size, id) => {
    const targeting = new Map();
    const slot = make({
      getAdUnitPath: () => path,
      getSlotElementId: () => id,
      getSlotId: () => ({ getId: () => path + "_0", getName: () => path, getDomId: () => id, getAdUnitPath: () => path }),
      getSizes: list,
      getResponseInformation: none,
      setTargeting(k, v) { targeting.set(k, [].concat(v)); return slot; },
      getTargeting: (k) => targeting.get(k) || [],
      getTargetingKeys: () => [...targeting.keys()],
    });
    slots.push(slot);
    return slot;
  };
  const mapping = () => { const m = []; return { addSize(a, b) { m.push([a, b]); return this; }, build: () => m }; };
  const queue = Array.isArray(old.cmd) ? old.cmd : [];
  const run = (f) => { try { typeof f === "function" && f(); } catch (e) { setTimeout(() => { throw e; }); } };
  const enums = new Proxy({}, { get: (_, k) => (typeof k === "string" ? k : undefined) });
  window.googletag = Object.assign(old, {
    apiReady: true, pubadsReady: true,
    defineSlot: define,
    defineOutOfPageSlot: (path, id) => define(path, [], id),
    display(id) { slots.filter((s) => s === id || s.getSlotElementId() === (id && id.id ? id.id : id)).forEach(render); },
    destroySlots(which) { if (which) which.forEach((s) => { const i = slots.indexOf(s); if (i >= 0) slots.splice(i, 1); }); else slots.length = 0; return true; },
    pubads: () => pubads, companionAds: () => companion, content: () => content,
    sizeMapping: mapping, enableServices: noop, setAdIframeTitle: noop, setConfig: noop, getConfig: () => ({}),
    openConsole: noop, disablePublisherConsole: noop, getVersion: () => "2026120401",
    enums: { OutOfPageFormat: enums, TrafficSource: enums },
    cmd: { push: (...f) => { f.forEach(run); return f.length; } },
  });
  queue.forEach(run);
})();
