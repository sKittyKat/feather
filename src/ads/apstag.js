// Stands in for Amazon's ad bidding: every auction ends at once, with no bids.
(() => {
  const old = window.apstag || {};
  const queue = Array.isArray(old._Q) ? old._Q : [];
  const api = {
    init(_, done) { if (typeof done === "function") setTimeout(done); },
    fetchBids(_, done) { if (typeof done === "function") setTimeout(() => done([]), 20); return Promise.resolve([]); },
    setDisplayBids() {}, targetingKeys: () => [], punt() {}, dpa() {}, rpa() {}, upa() {},
  };
  window.apstag = Object.assign(old, api, { _Q: { push: run } });
  function run(q) { const f = q && { i: api.init, f: api.fetchBids }[q[0]]; if (f) f(...(q[1] || [])); }
  queue.forEach(run);
})();
