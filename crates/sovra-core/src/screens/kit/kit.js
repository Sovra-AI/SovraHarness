// Built-in helpers for screens. Everything is made of text nodes, so words from a
// connected service can never become markup or code.
const ui = (() => {
  "use strict";
  function h(tag, props, ...children) {
    const element = document.createElement(tag);
    for (const [name, value] of Object.entries(props || {})) {
      if (value === null || value === undefined || value === false) continue;
      if (name.startsWith("on") && typeof value === "function") element.addEventListener(name.slice(2).toLowerCase(), value);
      else if (name === "class" || name === "className") element.className = value;
      else if (name === "style" && typeof value === "object") Object.assign(element.style, value);
      else if (name === "value" || name === "checked" || name === "disabled") element[name] = value;
      else element.setAttribute(name, value === true ? "" : String(value));
    }
    element.append(...children.flat(Infinity).filter(child => child !== null && child !== undefined && child !== false).map(child => child instanceof Node ? child : String(child)));
    return element;
  }
  const find = where => {
    const element = typeof where === "string" ? document.querySelector(where) : where;
    if (!element) throw new Error(`There is no element matching ${where}`);
    return element;
  };
  const show = (where, ...content) => { const element = find(where); element.replaceChildren(h("div", { class: "stack" }, content)); return element; };

  const day = value => {
    // A plain date has no time zone; reading it as midnight UTC shows the day before in the west.
    const plain = /^(\d{4})-(\d{2})-(\d{2})$/.exec(value);
    const date = plain ? new Date(+plain[1], plain[2] - 1, +plain[3]) : new Date(value);
    return value === null || value === undefined || value === "" || Number.isNaN(date.getTime()) ? null : date;
  };
  const date = (value, options = { dateStyle: "medium" }) => { const found = day(value); return found ? new Intl.DateTimeFormat(undefined, options).format(found) : "–"; };
  const number = (value, options) => value === null || value === undefined || value === "" || Number.isNaN(Number(value)) ? "–" : new Intl.NumberFormat(undefined, options).format(Number(value));
  const money = (value, currency) => number(value, { style: "currency", currency });
  const daysUntil = value => {
    const found = day(value); if (!found) return null;
    const start = at => Date.UTC(at.getFullYear(), at.getMonth(), at.getDate());
    return Math.round((start(found) - start(new Date())) / 86400000);
  };

  // Services wrap their lists in different ways: take the first list found near the top.
  function rows(answer, depth = 0) {
    if (Array.isArray(answer)) return answer;
    if (!answer || typeof answer !== "object" || depth > 2) return [];
    for (const name of ["rows", "items", "data", "results", "records"]) if (Array.isArray(answer[name])) return answer[name];
    for (const value of Object.values(answer)) { const found = rows(value, depth + 1); if (found.length) return found; }
    return [];
  }
  const text = value => value === null || value === undefined ? "" : typeof value === "object" && !(value instanceof Node) ? JSON.stringify(value) : value;
  const title = key => { const words = String(key).replace(/[_-]+/g, " ").replace(/([a-z])([A-Z])/g, "$1 $2").trim(); return words.charAt(0).toUpperCase() + words.slice(1).toLowerCase(); };

  function table(list, columns, options = {}) {
    const shown = (columns || Object.keys(list[0] || {})).map(column => typeof column === "string" ? { key: column } : column);
    if (!list.length) return empty(options.empty);
    const body = h("tbody"); let sorted = null, up = true;
    const compare = (a, b) => {
      if (a === b) return 0; if (a === null || a === undefined) return 1; if (b === null || b === undefined) return -1;
      const order = typeof a === "number" && typeof b === "number" ? a - b : String(a).localeCompare(String(b), undefined, { numeric: true });
      return up ? order : -order;
    };
    const draw = () => body.replaceChildren(...(sorted ? [...list].sort((a, b) => compare(a[sorted], b[sorted])) : list).map(row => {
      const open = options.onRow && (() => options.onRow(row));
      return h("tr", open ? { tabindex: "0", onclick: open, onkeydown: event => { if (event.key === "Enter" && event.target === event.currentTarget) open(); } } : {},
        shown.map(column => h("td", { class: typeof row[column.key] === "number" ? "number" : null }, text(column.show ? column.show(row[column.key], row) : row[column.key]))));
    }));
    const head = h("tr", {}, shown.map(column => {
      const cell = h("th", { scope: "col" }, h("button", { onclick: () => {
        up = sorted === column.key ? !up : true; sorted = column.key;
        for (const other of head.children) other.removeAttribute("aria-sort");
        cell.setAttribute("aria-sort", up ? "ascending" : "descending"); draw();
      } }, column.title || title(column.key)));
      return cell;
    }));
    draw();
    return h("div", { class: "scroll" }, h("table", {}, h("thead", {}, head), body));
  }
  const tone = word => word === "good" || word === "bad" ? word : null;
  const stat = (label, value, note) => tone(note) ? h("div", { class: "card stat" }, h("span", { class: "dim" }, label), h("b", { class: note }, value)) : h("div", { class: "card stat" }, h("span", { class: "dim" }, label), h("b", {}, value), note && h("span", { class: "dim" }, note));
  const card = (heading, ...content) => h("section", { class: "card" }, heading && h("h2", {}, heading), content);
  const badge = (label, tone) => h("span", { class: `badge ${tone || ""}` }, label);
  const empty = message => h("p", { class: "notice" }, message || "Nothing to show yet.");
  const button = (label, onclick, options = {}) => h("button", { type: "button", class: options.primary ? "primary" : null, onclick }, label);
  function bars(items, options = {}) {
    if (!items.length) return empty(options.empty);
    const most = Math.max(...items.map(item => Number(item.value) || 0), 0) || 1;
    return h("div", { class: "bars" }, items.map(item => [
      h("span", {}, item.label), h("i", { "aria-hidden": "true", style: { width: `${Math.max(0, Number(item.value) || 0) / most * 100}%` } }),
      h("span", {}, options.show ? options.show(item.value) : number(item.value))]));
  }
  function line(items, options = {}) {
    if (items.length < 2) return empty(options.empty || "Not enough to draw a line yet.");
    const values = items.map(item => Number(item.value) || 0);
    const low = Math.min(...values, 0), high = Math.max(...values), range = high - low || 1;
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg"), path = document.createElementNS(svg.namespaceURI, "path");
    svg.setAttribute("viewBox", "0 0 600 180"); svg.setAttribute("class", "line"); svg.setAttribute("role", "img");
    svg.setAttribute("aria-label", options.label || `From ${number(values[0])} to ${number(values[values.length - 1])}`);
    path.setAttribute("d", values.map((value, at) => `${at ? "L" : "M"}${(4 + at / (values.length - 1) * 592).toFixed(1)} ${(172 - (value - low) / range * 164).toFixed(1)}`).join(""));
    svg.append(path);
    return h("div", {}, svg, h("div", { class: "row dim", style: { justifyContent: "space-between" } }, h("span", {}, items[0].label), h("span", {}, items[items.length - 1].label)));
  }
  function board(list, key, draw, order, options = {}) {
    if (!list.length) return empty(options.empty);
    const groups = new Map((order || []).map(name => [name, []]));
    for (const row of list) { const name = text(row[key]) || "Other"; if (!groups.has(name)) groups.set(name, []); groups.get(name).push(row); }
    // Small models invent stages. Empty columns would push the real records out of view.
    const columns = [...groups].filter(([, group]) => group.length || options.keepEmpty);
    return h("div", { class: "board" }, columns.map(([name, group]) => h("section", {}, h("h3", {}, `${name} (${group.length})`), group.map(row => h("div", { class: "card" }, draw(row))))));
  }
  // Every place filled by `load`, so it can be filled again after a change.
  const loads = new Map(); let started = 0, whole = null, markup = [];
  // Loads, shows progress, and on failure says so with a way to try again.
  async function load(where, get, draw) {
    const place = find(where);
    loads.set(place, () => load(where, get, draw)); started++;
    show(place, h("p", { class: "dim", role: "status" }, "Loading…"));
    try { show(place, draw(await get())); }
    catch (error) {
      show(place, h("div", { class: "notice", role: "alert" }, h("p", {}, error.message || "This could not be loaded."), button("Try again", () => load(where, get, draw))));
    }
  }
  // Runs the screen's own script. Without `load` there is nothing to fill again, so
  // a refresh puts the first markup back and runs the script from the top.
  function start(script) {
    whole = script; markup = [...document.body.childNodes].filter(node => node.nodeName !== "SCRIPT").map(node => node.cloneNode(true));
    return script().catch(error => { setTimeout(() => { throw error; }); });
  }
  async function refresh() {
    const places = [...loads].filter(([place]) => place.isConnected);
    if (places.length) { for (const [, again] of places) await again(); return; }
    loads.clear();
    for (const node of [...document.body.childNodes]) if (node.nodeName !== "SCRIPT") node.remove();
    document.body.prepend(...markup.map(node => node.cloneNode(true)));
    if (whole) await whole();
  }
  // Sovra says when a change the person agreed to went through. Old records left on
  // show would invite the same change twice, unless the screen already reloaded them.
  window.addEventListener("sovra-changed", () => { const before = started; setTimeout(() => { if (started === before) refresh(); }, 400); });
  // The browser's own message box cannot open here, so its words go on the page.
  window.alert = message => {
    const note = h("div", { class: "notice row", role: "alert" }, h("span", {}, message), button("OK", () => note.remove()));
    document.body.prepend(note);
  };
  return Object.freeze({ h, show, load, refresh, start, rows, table, stat, card, badge, empty, button, bars, line, board, date, number, money, daysUntil, title });
})();
