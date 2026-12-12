(function () {
  var T = "__T__";
  var framed = window.parent !== window;
  function send(m) {
    if (!framed) return;
    m.type = "alweice-picture";
    try { window.parent.postMessage(m, "*"); } catch (e) {}
  }
  window.open = function () { return null; };
  ["RTCPeerConnection", "webkitRTCPeerConnection", "RTCDataChannel"].forEach(function (k) {
    try { delete window[k]; } catch (e) {}
    try { if (k in window) Object.defineProperty(window, k, { value: undefined, configurable: false }); } catch (e) {}
  });
  document.addEventListener("click", function (e) {
    var a = e.target && e.target.closest ? e.target.closest("a[href], area[href]") : null;
    if (a && (a.getAttribute("href") || "").charAt(0) !== "#") e.preventDefault();
  }, true);
  document.addEventListener("submit", function (e) { e.preventDefault(); }, true);
  document.addEventListener("keydown", function (e) { if (e.key === "Escape") send({ key: "Escape" }); }, true);
  var last = -1, queued = false;
  function report() {
    queued = false;
    var h = Math.ceil(document.documentElement.scrollHeight);
    if (h !== last) { last = h; send({ height: h }); }
  }
  // A timer, not requestAnimationFrame: Chromium stops animation frames in a cross-origin frame
  // that is off screen, and a picture must report its height there too.
  function later() { if (!queued) { queued = true; setTimeout(report, 16); } }
  if (window.ResizeObserver) new ResizeObserver(later).observe(document.documentElement);
  new MutationObserver(later).observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
  function loaded() { report(); if (T) send({ ready: T }); }
  // The card pings after each load of its frame: a ready sent before a navigation would not
  // tell it which page is there now, an answer from this page does.
  window.addEventListener("message", function (e) {
    if (T && e.source === window.parent && e.data && e.data.type === "alweice-picture-ping") send({ ready: T });
  });
  if (document.readyState === "complete") loaded(); else window.addEventListener("load", loaded);
})();
