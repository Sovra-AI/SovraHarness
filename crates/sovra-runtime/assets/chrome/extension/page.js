// Injected into the top document's isolated world. Keep this file free of
// imports: Chrome copies the classic script in as a file, then calls
// globalThis.sovraPageCommand.

function sovraBlockReason(element) {
  const auto = `${element.autocomplete || ""} ${element.name || ""} ${element.id || ""}`;
  const type = String(element.type || "").toLowerCase();
  if (element instanceof HTMLInputElement && type === "password") {
    return "Sovra will not type a password. Type it yourself on the page.";
  }
  if (/(?:password|one-time-code)/i.test(auto)) {
    return "Sovra will not type a password. Type it yourself on the page.";
  }
  if (/(?:cc-|card|cvv|cvc|payment|transaction-)/i.test(auto)) {
    return "Sovra will not fill a payment field. Enter the card yourself on the page.";
  }
  return null;
}

function sovraPageCommand(token, command) {
  const TEXT_LIMIT = 8000;
  const CONTROL_LIMIT = 100;
  const key = Symbol.for("ai.sovra.chrome.page");
  const fail = (error) => ({error});
  if (command.action === "share") {
    if (!["http:", "https:"].includes(location.protocol)) return fail("Open an HTTP or HTTPS page.");
    globalThis[key] = {token, href: location.href, refs: new Map()};
    return {origin: location.origin};
  }
  const state = globalThis[key];
  if (!state || state.token !== token || state.href !== location.href) {
    return fail("The page changed. Take a new snapshot.");
  }
  if (command.action === "stop") {
    delete globalThis[key];
    return {};
  }
  const normalize = (text) => (text || "").trim().replace(/\s+/g, " ").slice(0, 160);
  function visible(element) {
    if (element.closest('[hidden],[inert],[aria-hidden="true"]')) return false;
    return element.checkVisibility
      ? element.checkVisibility({checkOpacity: true, checkVisibilityCSS: true})
      : getComputedStyle(element).visibility === "visible" && element.getClientRects().length > 0;
  }
  // The words of the page are read from here down, so its links are too.
  function fromHereDown(rect) {
    return rect.width > 0 && rect.height > 0 && rect.right > 0 && rect.left < innerWidth && rect.bottom > 0;
  }
  function onScreen(rect) {
    return fromHereDown(rect) && rect.top < innerHeight;
  }
  function labelText(element) {
    if (!element) return "";
    const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
    let text = "";
    for (let count = 0; count < 256 && text.length < 160; count++) {
      const node = walker.nextNode();
      if (!node) break;
      const parent = node.parentElement;
      if (parent && !parent.closest("script,style,textarea,input,select,[contenteditable]") && visible(parent)) {
        text += node.textContent.trim().slice(0, 160) + " ";
      }
    }
    return normalize(text);
  }
  function describe(element) {
    const blocked = sovraBlockReason(element);
    if (blocked) {
      if (!element.isConnected || !visible(element)) return null;
      if (!fromHereDown(element.getBoundingClientRect())) return null;
      const reason = blocked.includes("payment") ? "payment" : "password";
      return {kind: "blocked", reason, label: ""};
    }
    if (!element.isConnected || element.matches(':disabled,[aria-disabled="true"]') || !visible(element)) return null;
    const rect = element.getBoundingClientRect();
    if (!fromHereDown(rect)) return null;
    // Something else may lie over it. Further down, that is checked when it is used.
    if (onScreen(rect)) {
      const x = (Math.max(0, rect.left) + Math.min(innerWidth, rect.right)) / 2;
      const y = (Math.max(0, rect.top) + Math.min(innerHeight, rect.bottom)) / 2;
      if (!element.contains(document.elementFromPoint(x, y))) return null;
    }
    let kind;
    let destination;
    if (element instanceof HTMLAnchorElement && element.hasAttribute("href")) {
      if (!["http:", "https:"].includes(element.protocol) ||
          element.username || element.password || element.href.length > 2048) return null;
      kind = "link";
      destination = element.href;
    } else if (element instanceof HTMLButtonElement) {
      kind = "button";
    } else if (element instanceof HTMLTextAreaElement ||
               (element instanceof HTMLInputElement && ["text", "search"].includes(element.type))) {
      if (element.readOnly) return null;
      kind = "field";
    } else {
      return null;
    }
    const label = normalize(element.getAttribute("aria-label") || labelText(element.labels?.[0]) ||
      (kind === "field" ? element.placeholder || element.name : labelText(element)) || element.title ||
      element.querySelector("img[alt]")?.alt);
    if (!label) return null;
    return {kind, label, destination};
  }
  // From the top of what is on screen downwards, so an ordinary page is read
  // without scrolling through it one screen at a time.
  function readableText() {
    const walker = document.createTreeWalker(document.body || document.documentElement, NodeFilter.SHOW_TEXT);
    const range = document.createRange();
    let text = "";
    for (let count = 0; count < 12000 && text.length < TEXT_LIMIT; count++) {
      const node = walker.nextNode();
      if (!node) break;
      const parent = node.parentElement;
      if (!parent || !node.textContent.trim() ||
          parent.closest("script,style,noscript,template,textarea,input,select,[contenteditable]") || !visible(parent)) continue;
      range.selectNodeContents(node);
      const rect = range.getBoundingClientRect();
      if (rect.width > 0 && rect.height > 0 && rect.bottom > 0) text += node.textContent.trim().slice(0, TEXT_LIMIT) + " ";
    }
    return text.trim().slice(0, TEXT_LIMIT);
  }
  if (command.action === "snapshot") {
    state.refs.clear();
    // Short, so a small model can repeat it, and different on every page, so
    // an old one never means another button.
    const mark = Array.from(crypto.getRandomValues(new Uint8Array(3)), n => (n % 36).toString(36)).join("");
    // A long menu must not push out what the page is about.
    const found = [];
    let sensitive = false;
    for (const element of document.querySelectorAll("a[href],button,input,textarea")) {
      if (found.length === 1000) break;
      const info = describe(element);
      if (!info) continue;
      if (info.kind === "blocked" && onScreen(element.getBoundingClientRect())) {
        if (info.reason === "payment" ||
            (info.reason === "password" && typeof element.value === "string" && element.value.length > 0)) {
          sensitive = true;
        }
      }
      const rank = info.kind === "field" || info.kind === "blocked" ? 0
        : element.closest("main,article,[role=main]") ? 1
          : element.closest("nav,aside,header,footer") ? 3 : 2;
      found.push({element, info, rank, place: found.length});
    }
    const chosen = found.sort((a, b) => a.rank - b.rank || a.place - b.place).slice(0, CONTROL_LIMIT)
      .sort((a, b) => a.place - b.place);
    const controls = [];
    for (const {element, info} of chosen) {
      const ref = `${mark}-${controls.length + 1}`;
      state.refs.set(ref, {element, info});
      const row = {ref, kind: info.kind};
      if (info.kind === "blocked") row.reason = info.reason;
      else row.label = info.label;
      controls.push(row);
    }
    const text = readableText();
    return {
      title: document.title.slice(0, 160), url: location.href.slice(0, 2000), text, controls,
      more: text.length >= TEXT_LIMIT, sensitive,
    };
  }
  if (command.action === "scroll") {
    if (!["up", "down"].includes(command.direction)) return fail("Unknown scroll direction.");
    state.refs.clear();
    const before = scrollY;
    window.scrollBy({top: (command.direction === "down" ? 1 : -1) * innerHeight * 1.5, behavior: "instant"});
    return {moved: scrollY !== before};
  }
  const saved = state.refs.get(command.ref);
  if (!saved) return fail("That control changed. Take a new snapshot.");
  const blocked = sovraBlockReason(saved.element);
  if (blocked) return fail(blocked);
  if (saved.element.isConnected && !onScreen(saved.element.getBoundingClientRect())) {
    saved.element.scrollIntoView({block: "center", behavior: "instant"});
  }
  if (JSON.stringify(describe(saved.element)) !== JSON.stringify(saved.info)) {
    return fail("That control changed. Take a new snapshot.");
  }
  const {element, info} = saved;
  if (command.action === "fill") {
    if (info.kind !== "field" || typeof command.text !== "string" || command.text.length > 4000) return fail("Invalid text field request.");
  } else if (command.action !== "click" || !["button", "link"].includes(info.kind)) {
    return fail("Invalid click request.");
  }
  if (command.phase === "preview") return info;
  state.refs.clear();
  if (command.action === "click") {
    // A link that asks for a new tab is blocked as a pop-up without a real
    // click, and the task would lose the page. Follow it in this tab.
    if (info.kind === "link" && element.target && element.target !== "_self") element.target = "_self";
    element.click();
  } else {
    element.focus();
    element.value = command.text;
    element.dispatchEvent(new Event("input", {bubbles: true}));
    element.dispatchEvent(new Event("change", {bubbles: true}));
    if (command.submit === true) {
      const enter = {key: "Enter", code: "Enter", keyCode: 13, which: 13, bubbles: true, cancelable: true};
      const unhandled = element.dispatchEvent(new KeyboardEvent("keydown", enter));
      element.dispatchEvent(new KeyboardEvent("keyup", enter));
      if (unhandled) element.form?.requestSubmit();
    }
  }
  return {applied: true};
}

globalThis.sovraBlockReason = sovraBlockReason;
globalThis.sovraPageCommand = sovraPageCommand;
