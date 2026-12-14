// Smooth video on YouTube (also when embedded in other sites).
// If this PC's graphics chip can't decode AV1 (or VP9), YouTube is told that format isn't available,
// so it sends one the chip can decode. Decoding 1080p/4K AV1 in software costs a lot of CPU and
// memory and drops frames; hardware decoding is nearly free. Nothing changes on PCs that decode the
// format in hardware. YouTube always offers H.264, so a fallback always exists.
(() => {
  if (!/(^|\.)(youtube\.com|youtube-nocookie\.com)$/.test(location.hostname)) return;
  const MS = window.MediaSource;
  const mc = navigator.mediaCapabilities;
  if (!MS || typeof MS.isTypeSupported !== "function" || !mc || typeof mc.decodingInfo !== "function") return;

  // null: not known yet (allowed), true: decoded on the graphics chip, false: software only.
  const hw = { av1: null, vp9: null };
  const decodingInfo = mc.decodingInfo.bind(mc);
  const probe = (key, contentType) =>
    decodingInfo({ type: "media-source", video: { contentType, width: 1920, height: 1080, bitrate: 4000000, framerate: 30 } })
      .then((r) => { hw[key] = !!(r.supported && r.powerEfficient); }, () => {});
  probe("av1", 'video/mp4; codecs="av01.0.08M.08"');
  probe("vp9", 'video/webm; codecs="vp09.00.40.08"');

  const avoid = (type) => {
    const t = String(type || "").toLowerCase();
    if (t.includes("av01")) return hw.av1 === false;
    if (/\bvp0?9/.test(t)) return hw.vp9 === false;
    return false;
  };
  const patch = (obj, name, wrap) => {
    const orig = obj[name];
    Object.defineProperty(obj, name, { value: wrap(orig), configurable: true, writable: true, enumerable: false });
  };

  patch(MS, "isTypeSupported", (orig) => function isTypeSupported(type) {
    return avoid(type) ? false : orig.call(this, type);
  });
  patch(HTMLMediaElement.prototype, "canPlayType", (orig) => function canPlayType(type) {
    return avoid(type) ? "" : orig.call(this, type);
  });
  patch(Object.getPrototypeOf(mc), "decodingInfo", (orig) => function decodingInfo(config) {
    if (config && config.video && avoid(config.video.contentType)) {
      return Promise.resolve({ supported: false, smooth: false, powerEfficient: false, configuration: config });
    }
    return orig.call(this, config);
  });
})();
