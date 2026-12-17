// The calls a screen made in Sovra may use. Runs before the shared bridge, which
// hands over `request` and freezes the result as `window.sovra`.
(() => {
  "use strict";
  const problems = [];
  let report = null, loaded = false, sent = 0;
  const words = value => String(value && value.message || value || "Something went wrong").slice(0, 500);
  function problem(value) {
    const text = words(value);
    if (problems.includes(text) || problems.length >= 8) return;
    problems.push(text);
    if (loaded && report && sent++ < 5) report({ type: "problem", message: text }).catch(() => {});
  }
  window.addEventListener("error", event => problem(event.error || event.message));
  window.addEventListener("unhandledrejection", event => problem(event.reason));
  document.addEventListener("securitypolicyviolation", event => {
    problem(`Blocked: ${event.blockedURI || "inline code"} (${event.effectiveDirective}). Screens have no internet access.`);
  });

  Object.defineProperty(window, "__sovraScreenCalls", { configurable: true, value: request => {
    report = request;
    // "Loaded" is sent once the first data has arrived, so a screen that breaks on
    // real answers is reported as broken. The limit covers a slow service.
    let waiting = 0, quiet = 0;
    const started = Date.now();
    const settle = () => {
      const late = Date.now() - started > 12000;
      quiet = waiting === 0 && document.readyState === "complete" ? quiet + 1 : 0;
      if (quiet < 3 && !late) { setTimeout(settle, 200); return; }
      loaded = true;
      request({ type: "loaded", problems: problems.slice() }).catch(() => {});
    };
    setTimeout(settle, 200);

    async function data(name, details = {}) {
      waiting++;
      try { return await request({ type: "data", name: String(name), arguments: details ?? {} }); }
      finally { waiting--; }
    }
    return {
      version: 1,
      data,
      recall: () => request({ type: "recall" }),
      remember: value => request({ type: "remember", value }),
      ask: text => request({ type: "ask", text: String(text) }),
      openLink: url => request({ type: "open_link", url: String(url) })
    };
  }, writable: true });

  Object.defineProperty(window, "__sovraChanged", { value: () => { window.dispatchEvent(new CustomEvent("sovra-changed")); } });

  // Point at a part of the screen to talk about it. Only Sovra's own button starts it.
  let stop = null;
  function describe(element) {
    const kind = { BUTTON: "button", TABLE: "table", TR: "table row", TH: "column heading", TD: "table cell", INPUT: "box", SELECT: "list", H1: "heading", H2: "heading", H3: "heading", SVG: "chart" }[element.tagName.toUpperCase()] || "part";
    const text = (element.getAttribute("aria-label") || element.innerText || "").replace(/\s+/g, " ").trim().slice(0, 60);
    const id = element.id ? ` #${element.id}` : "";
    return text ? `the ${kind} “${text}”${id}` : `the ${kind}${id || ` <${element.tagName.toLowerCase()}>`}`;
  }
  Object.defineProperty(window, "__sovraPick", { value: on => {
    if (stop) { stop(); stop = null; }
    if (!on || !report) return;
    let marked = null, outline = "";
    const unmark = () => { if (marked) marked.style.outline = outline; marked = null; };
    const over = event => {
      unmark();
      if (!(event.target instanceof Element) || !event.target.style) return;
      marked = event.target; outline = marked.style.outline;
      marked.style.outline = "2px solid var(--sovra-primary)";
    };
    const press = event => {
      event.preventDefault(); event.stopImmediatePropagation();
      const part = event.target instanceof Element ? describe(event.target) : "";
      if (stop) { stop(); stop = null; }
      if (part) report({ type: "picked", part }).catch(() => {});
    };
    const swallow = event => { event.preventDefault(); event.stopImmediatePropagation(); };
    window.addEventListener("pointerover", over, true);
    window.addEventListener("pointerdown", swallow, true);
    window.addEventListener("click", press, true);
    stop = () => {
      unmark();
      window.removeEventListener("pointerover", over, true);
      window.removeEventListener("pointerdown", swallow, true);
      window.removeEventListener("click", press, true);
    };
  }, writable: false, configurable: false });
})();
