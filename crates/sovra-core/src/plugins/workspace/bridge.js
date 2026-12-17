(() => {
  "use strict";
  // Every frame gets these restrictions before publisher scripts. The response
  // policy also denies frames, workers, remote resources and ordinary networking.
  for (const name of ["RTCPeerConnection", "webkitRTCPeerConnection", "RTCDataChannel", "Worker", "SharedWorker", "indexedDB", "webkitIndexedDB", "localStorage", "sessionStorage", "caches", "openDatabase"]) {
    Object.defineProperty(window, name, { value: undefined, configurable: false, writable: false });
  }
  const post = window.ipc.postMessage.bind(window.ipc);
  const pending = new Map();
  // A screen's request may wait for the person to answer a question.
  const patience = window.__sovraScreenCalls ? 200000 : 75000;
  let next = 0;
  let queue = Promise.resolve();
  let uncertain = false;
  let queued = 0;
  // Leaving asks first only when something may be lost: an interaction since
  // the last successful save. A page that knows better says so itself.
  let changes = 0, saved = 0, declared = null;
  for (const name of ["input", "change", "click", "drop", "keydown"]) {
    window.addEventListener(name, () => { changes++; }, { capture: true, passive: true });
  }
  function save(value, expected_revision) {
    const at = changes;
    return request({ type: "save_state", expected_revision, value }).then(result => { saved = at; return result; });
  }
  Object.defineProperty(window, "__sovraUnsaved", { value: () => declared ?? changes > saved, writable: false, configurable: false });
  function request(action) {
    if (queued >= 32) return Promise.reject(new Error("Too many workspace actions are waiting. Wait for them to finish."));
    queued++;
    const run = () => new Promise((resolve, reject) => {
      if (uncertain) { reject(new Error("An earlier action did not finish. Reopen the workspace before trying another change.")); return; }
      if (next === 0xffffffff) { reject(new Error("Reopen this workspace to continue.")); return; }
      const request_id = ++next;
      const message = JSON.stringify({ version: 1, request_id, action });
      if (new TextEncoder().encode(message).length > 66560) {
        reject(new Error("This workspace action contains too much data.")); return;
      }
      const timer = setTimeout(() => {
        uncertain = true;
        pending.delete(request_id);
        reject(new Error("Sovra did not finish this action. Your draft is still here. Reopen the workspace before retrying a change."));
      }, patience);
      pending.set(request_id, { resolve, reject, timer });
      try { post(message); }
      catch (error) {
        uncertain = true;
        pending.delete(request_id);
        clearTimeout(timer);
        reject(error);
      }
    });
    const result = queue.then(run, run);
    queue = result.catch(() => {});
    return result.finally(() => { queued--; });
  }
  Object.defineProperty(window, "__sovraReceive", { value: reply => {
    if (!reply || reply.version !== 1) return;
    const entry = pending.get(reply.request_id);
    if (!entry) return;
    if (reply.fatal === true) uncertain = true;
    pending.delete(reply.request_id);
    clearTimeout(entry.timer);
    if (reply.status === "ok") entry.resolve(reply.value);
    else entry.reject(new Error(reply.message || "The workspace action failed."));
  }, writable: false, configurable: false });
  Object.defineProperty(window, "__sovraTheme", { value: theme => {
    if (!document.documentElement) return;
    for (const [name, value] of Object.entries(theme.colors)) document.documentElement.style.setProperty(name, value);
    document.documentElement.style.accentColor = theme.colors["--sovra-primary"] || "auto";
    document.documentElement.style.fontSize = theme.font_size + "px";
    // WebKitGTK reports whole scales only; canvases need the display's real one.
    if (theme.pixel_ratio > 0) Object.defineProperty(window, "devicePixelRatio", { value: theme.pixel_ratio, configurable: true });
    document.documentElement.style.colorScheme = theme.dark ? "dark" : "light";
    document.documentElement.dataset.reduceMotion = String(theme.reduce_motion);
    window.dispatchEvent(new CustomEvent("sovra-theme", { detail: theme }));
  }, writable: false, configurable: false });
  // A screen made in Sovra loads its own calls first (screens/bridge.js). Both run
  // before any page script, so a page can never supply these itself.
  const screenCalls = window.__sovraScreenCalls;
  delete window.__sovraScreenCalls;
  Object.defineProperty(window, "sovra", { value: Object.freeze(screenCalls ? screenCalls(request) : {
    version: 1,
    prepareStats: counters => request({ type: "prepare_stats", stats: { counters } }),
    readState: () => request({ type: "read_state" }),
    saveState: save,
    setUnsaved: value => { declared = value === true; },
    callTool: (name, arguments_ = {}) => request({ type: "call_tool", name, arguments: arguments_ })
  }), writable: false, configurable: false });
})();
