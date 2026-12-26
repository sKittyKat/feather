// Stands in for Google's video ad kit. Players ask it for an ad before the video; it answers "no
// ad available" the way the real one does, so they go straight to the video.
(() => {
  const g = (window.google = window.google || {});
  if (g.ima && g.ima.VERSION) return;
  class Target {
    #on = new Map();
    addEventListener(types, f, _, scope) { for (const t of [].concat(types)) this.#on.set(t, [...(this.#on.get(t) || []), scope ? f.bind(scope) : f]); }
    removeEventListener(types) { for (const t of [].concat(types)) this.#on.delete(t); }
    fire(e) { for (const f of this.#on.get(e.type) || []) try { f(e); } catch (x) { setTimeout(() => { throw x; }); } }
  }
  const soft = (o = {}) => new Proxy(o, { get: (t, k) => (k in t || typeof k === "symbol" || k === "then" ? t[k] : () => undefined) });
  const names = (o) => Object.fromEntries(Object.entries(o));
  class AdError {
    getErrorCode() { return 1009; } getVastErrorCode() { return 303; } getInnerError() { return null; } getType() { return "adLoadError"; }
    getMessage() { return "The VAST response document is empty."; } toString() { return "AdError 1009: " + this.getMessage(); }
  }
  AdError.Type = { AD_LOAD: "adLoadError", AD_PLAY: "adPlayError" };
  AdError.ErrorCode = { VAST_EMPTY_RESPONSE: 1009, VAST_NO_ADS_AFTER_WRAPPER: 303, UNKNOWN_ERROR: 900 };
  class AdErrorEvent { constructor(e, ctx) { this.type = "adError"; this.e = e; this.ctx = ctx; } getError() { return this.e; } getUserRequestContext() { return this.ctx || {}; } }
  AdErrorEvent.Type = { AD_ERROR: "adError" };
  class AdEvent { constructor(type) { this.type = type; } getAd() { return null; } getAdData() { return {}; } }
  AdEvent.Type = names({ AD_BREAK_READY: "adBreakReady", AD_BUFFERING: "adBuffering", AD_CAN_PLAY: "adCanPlay", AD_METADATA: "adMetadata", AD_PROGRESS: "adProgress", ALL_ADS_COMPLETED: "allAdsCompleted", CLICK: "click", COMPLETE: "complete", CONTENT_PAUSE_REQUESTED: "contentPauseRequested", CONTENT_RESUME_REQUESTED: "contentResumeRequested", DURATION_CHANGE: "durationChange", FIRST_QUARTILE: "firstquartile", IMPRESSION: "impression", INTERACTION: "interaction", LINEAR_CHANGED: "linearChanged", LOADED: "loaded", LOG: "log", MIDPOINT: "midpoint", PAUSED: "pause", RESUMED: "resume", SKIPPABLE_STATE_CHANGED: "skippableStateChanged", SKIPPED: "skip", STARTED: "start", THIRD_QUARTILE: "thirdquartile", USER_CLOSE: "userClose", VIDEO_CLICKED: "videoClicked", VIDEO_ICON_CLICKED: "videoIconClicked", VOLUME_CHANGED: "volumeChange", VOLUME_MUTED: "mute" });
  class AdsManagerLoadedEvent {}
  AdsManagerLoadedEvent.Type = { ADS_MANAGER_LOADED: "adsManagerLoaded" };
  class AdDisplayContainer { initialize() {} destroy() {} }
  class AdsLoader extends Target {
    #settings = settings;
    getSettings() { return this.#settings; } contentComplete() {} destroy() {} getVersion() { return "3.700.0"; }
    requestAds(_, ctx) { setTimeout(() => this.fire(new AdErrorEvent(new AdError(), ctx)), 30); }
  }
  class AdsRequest { setAdWillAutoPlay() {} setAdWillPlayMuted() {} setContinuousPlayback() {} }
  class AdsRenderingSettings {}
  const settings = soft();
  g.ima = {
    VERSION: "3.700.0", AdDisplayContainer, AdError, AdErrorEvent, AdEvent, AdsLoader, AdsManagerLoadedEvent, AdsRenderingSettings, AdsRequest, settings,
    ImaSdkSettings: Object.assign(class { constructor() { return soft(); } }, { VpaidMode: { DISABLED: 0, ENABLED: 1, INSECURE: 2 }, CompanionBackfillMode: { ALWAYS: "always", ON_MASTER_AD: "on_master_ad" } }),
    ViewMode: { FULLSCREEN: "fullscreen", NORMAL: "normal" }, UiElements: { AD_ATTRIBUTION: "adAttribution", COUNTDOWN: "countdown" },
    CompanionAdSelectionSettings: Object.assign(class {}, { CreativeType: { ALL: "All", FLASH: "Flash", IMAGE: "Image" }, ResourceType: { ALL: "All", HTML: "Html", IFRAME: "IFrame", STATIC: "Static" }, SizeCriteria: { IGNORE: "IgnoreSize", SELECT_EXACT_MATCH: "SelectExactMatch", SELECT_NEAR_MATCH: "SelectNearMatch" } }),
    AdPodInfo: class {}, OmidAccessMode: { DOMAIN: "domain", FULL: "full", LIMITED: "limited" }, dai: { api: {} },
  };
})();
