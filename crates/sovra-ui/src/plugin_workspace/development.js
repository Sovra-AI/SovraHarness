// Fixed Development-mode UI operations. No caller-supplied scripts, selectors,
// input values, storage reads or host commands are exposed.
(() => {
  "use strict";
  let scope = "", observed = new Map(), serial = 0;
  const query = "button,input:not([type=hidden]),textarea,select,summary,a[href],[tabindex],[role=status],[role=alert],h1,h2,p";
  const visible = element => {
    const box = element.getBoundingClientRect(), style = getComputedStyle(element);
    return box.width > 0 && box.height > 0 && box.right > 0 && box.bottom > 0 && box.left < innerWidth && box.top < innerHeight && style.visibility !== "hidden" && style.display !== "none";
  };
  function role(element) {
    if (element.matches("button,summary")) return "Button";
    if (element.matches("select")) return "ComboBox";
    if (element.matches('input[type=checkbox]')) return "CheckBox";
    if (element.matches("input,textarea")) return "TextInput";
    return ({ status: "Status", alert: "Alert" })[element.getAttribute("role")] || "Article";
  }
  function label(element) {
    const named = element.getAttribute("aria-label") || element.getAttribute("aria-labelledby")?.split(/\s+/).map(id => document.getElementById(id)?.textContent || "").join(" ");
    if (named) return named.slice(0, 1024);
    if (element.matches("input,textarea,select")) return [...(element.labels || [])].map(item => { const copy = item.cloneNode(true); copy.querySelectorAll("input,textarea,select").forEach(control => control.remove()); return copy.textContent; }).join(" ").trim().slice(0, 256) || element.getAttribute("placeholder") || element.id;
    return (element.textContent || element.id).trim().slice(0, element.matches('[role=status],[role=alert],p') ? 2048 : 256);
  }
  function insert(element, text) {
    if (!element.matches('textarea,input:not([type=password]):not([type=file])') || element.disabled || element.readOnly) throw Error("Focus an editable workspace field first.");
    if (element.selectionStart == null) throw Error("This field does not support text input.");
    const start = element.selectionStart, end = element.selectionEnd;
    if (element.maxLength >= 0 && element.value.length - (end - start) + text.length > element.maxLength) throw Error("This field's text limit would be exceeded.");
    element.setRangeText(text, start, end, "end");
    element.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: text }));
  }
  Object.defineProperty(window, "__sovraDevelopment", { configurable: false, writable: false, value: (request, namespace) => {
    try {
      if (request.action === "inspect") {
        scope = namespace; observed = new Map(); serial++;
        const nodes = [...document.querySelectorAll(query)].slice(0, 400);
        nodes.sort((a, b) => Number(visible(b)) - Number(visible(a)));
        const elements = nodes.slice(0, 160).map((element, index) => {
          const target = `${scope}:${serial}:${index}`, box = element.getBoundingClientRect(); observed.set(target, element);
          return { target, label: label(element), role: role(element), visible: visible(element), disabled: element.disabled === true,
            checked: element.matches('input[type=checkbox]') ? element.checked : null,
            bounds: { x: box.x, y: box.y, width: box.width, height: box.height } };
        });
        return { ok: true, value: { elements, total: nodes.length, truncated: nodes.length > elements.length } };
      }
      if (scope !== namespace) throw Error("Inspect this workspace before acting.");
      let element = request.target ? observed.get(request.target) : document.activeElement;
      if (!element?.isConnected || !visible(element) || element.disabled) throw Error("This workspace control moved or is unavailable. Inspect again.");
      switch (request.action) {
        case "click": element.focus(); element.click(); break;
        case "scroll": window.scrollBy(0, -request.lines * 40); break;
        case "type": insert(element, request.text); break;
        case "key": {
          const key = request.key.toLowerCase();
          if (["cmd-a", "ctrl-a", "secondary-a"].includes(key) && element.matches("input,textarea")) element.select();
          else if (key === "backspace" && element.matches("input,textarea")) {
            if (element.selectionStart === element.selectionEnd) element.selectionStart = Math.max(0, element.selectionStart - 1);
            insert(element, "");
          } else if (element.matches("select") && ["up", "down", "arrowup", "arrowdown"].includes(key)) {
            element.selectedIndex = Math.max(0, Math.min(element.options.length - 1, element.selectedIndex + (key.includes("up") ? -1 : 1)));
            element.dispatchEvent(new Event("input", { bubbles: true })); element.dispatchEvent(new Event("change", { bubbles: true }));
          } else if ((key === "enter" || key === "space") && element.matches("button,summary,input[type=checkbox]")) element.click();
          else if (key === "enter" && element.matches("textarea")) insert(element, "\n");
          else if (key === "tab" || key === "shift-tab") {
            const focusable = [...document.querySelectorAll("button,input,textarea,select,summary,a[href],[tabindex]")].filter(item => visible(item) && !item.disabled && item.tabIndex >= 0);
            const index = focusable.indexOf(element), next = key === "tab" ? index + 1 : index - 1;
            focusable[(next + focusable.length) % focusable.length]?.focus();
          } else {
            const mapped = ({ left: "ArrowLeft", right: "ArrowRight", up: "ArrowUp", down: "ArrowDown", home: "Home", end: "End", escape: "Escape", enter: "Enter" })[key];
            if (!mapped) throw Error("That workspace key is not supported.");
            element.dispatchEvent(new KeyboardEvent("keydown", { key: mapped, bubbles: true, cancelable: true }));
          }
          break;
        }
        default: throw Error("Unsupported workspace UI operation.");
      }
      return { ok: true, value: { input_delivered: true, next: "Inspect to verify the result; saving may still be in progress." } };
    } catch (error) { return { ok: false, error: String(error.message || "Workspace control failed.").slice(0, 1024) }; }
  }});
})();
