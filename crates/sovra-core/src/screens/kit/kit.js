// Built-in helpers for screens. Everything is made of text nodes, so words from a
// connected service can never become markup or code.
const ui = (() => {
  "use strict";
  const root = document.documentElement;
  const themed = () => { root.dataset.theme = root.style.colorScheme === "light" ? "light" : "dark"; };
  themed();
  const charts = new Set();
  window.addEventListener("sovra-theme", () => { themed(); for (const draw of charts) draw(); });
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
    element.append(...children.flat(Infinity).filter(child => child !== null && child !== undefined && child !== false).map(child => child instanceof Node ? child : typeof child === "object" ? piece(child) : String(child)));
    return element;
  }
  // A record written as {title, note, tone, actions} works wherever content does: models
  // use the list's form on boards and cards too, and it must never show as "[object Object]".
  function piece(item) {
    if (!("title" in item || "label" in item || "note" in item)) return h("span", {}, Object.values(item).filter(value => value !== null && typeof value !== "object").join(" · "));
    return h("div", { class: "piece" }, h("b", {}, item.title || item.label || "Untitled"), item.note && h("span", { class: "dim" }, item.note), item.date && badge(when(item.date), tone(item.tone)), item.side, item.actions && h("div", { class: "row" }, item.actions));
  }
  const find = where => {
    const element = typeof where === "string" ? document.querySelector(where) : where;
    if (!element) throw new Error(`There is no element matching ${where}`);
    return element;
  };
  // Things arrive once. A refresh after a change must not replay the entrance.
  const seen = new WeakSet();
  const show = (where, ...content) => { const element = find(where); element.replaceChildren(h("div", { class: `stack ${seen.has(element) ? "" : "arrive"}` }, content)); return element; };

  const day = value => {
    // A plain date has no time zone; reading it as midnight UTC shows the day before in the west.
    const plain = /^(\d{4})-(\d{2})-(\d{2})$/.exec(value);
    const date = plain ? new Date(+plain[1], plain[2] - 1, +plain[3]) : new Date(value);
    return value === null || value === undefined || value === "" || Number.isNaN(date.getTime()) ? null : date;
  };
  const date = (value, options = { dateStyle: "medium" }) => { const found = day(value); return found ? new Intl.DateTimeFormat(undefined, options).format(found) : "–"; };
  const number = (value, options) => value === null || value === undefined || value === "" || Number.isNaN(Number(value)) ? "–" : new Intl.NumberFormat(undefined, options).format(Number(value));
  const money = (value, currency) => number(value, { style: "currency", currency, minimumFractionDigits: Number.isInteger(Number(value)) ? 0 : 2, maximumFractionDigits: Number.isInteger(Number(value)) ? 0 : 2 });
  const daysUntil = value => {
    const found = day(value); if (!found) return null;
    const start = at => Date.UTC(at.getFullYear(), at.getMonth(), at.getDate());
    return Math.round((start(found) - start(new Date())) / 86400000);
  };

  const when = value => {
    const days = daysUntil(value); if (days === null) return "No date";
    if (days < 0) return days === -1 ? "1 day late" : `${-days} days late`;
    return days === 0 ? "Today" : days === 1 ? "Tomorrow" : days <= 21 ? `In ${days} days` : date(value);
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
  const tones = ["good", "warn", "bad", "accent"];
  const tone = word => tones.includes(word) ? word : null;
  // Drawn by the Lucide package, which Sovra adds when a screen uses icons.
  function icon(name) {
    const key = String(name || "").split(/[-_ ]+/).map(part => part.charAt(0).toUpperCase() + part.slice(1)).join("");
    const shape = window.lucide && (window.lucide[key] || (window.lucide.icons || {})[key]);
    if (!shape || !window.lucide.createElement) return null;
    const svg = window.lucide.createElement(shape); svg.setAttribute("class", "icon"); svg.setAttribute("aria-hidden", "true");
    return svg;
  }
  const header = (heading, note, ...actions) => h("header", { class: "header" }, h("div", {}, h("h1", {}, heading), note && h("p", {}, note)), actions.length > 0 && h("div", { class: "row" }, actions));
  const section = (heading, ...content) => h("section", { class: "section" }, heading && h("header", {}, h("h2", {}, heading)), content);
  function stat(label, value, note, options = {}) {
    const mood = tone(note) || tone(options.tone);
    return h("div", { class: "stat" }, h("span", {}, options.icon && icon(options.icon), label), h("b", { class: mood }, value), !tone(note) && note && h("span", {}, note));
  }
  function hero(label, value, note, options = {}) {
    const mood = tone(note) || tone(options.tone);
    return h("section", { class: `hero ${mood || ""}` }, h("div", {}, h("div", { class: "label" }, options.icon && icon(options.icon), label), h("b", {}, value), !tone(note) && note && h("p", {}, note), options.actions && h("div", { class: "row" }, options.actions)), options.aside && h("div", { class: "aside" }, options.aside));
  }
  const words = item => h("div", { class: "words" }, h("b", {}, item.title || "Untitled"), item.note && h("span", {}, item.note));
  const ending = item => [item.side !== undefined && item.side !== null && h("div", { class: "side" }, item.side), item.actions && h("div", { class: "row" }, item.actions)];
  const list = (all, draw, options = {}) => all.length ? h("div", { class: "list" }, all.map(row => {
    const item = draw(row); if (item instanceof Node || Array.isArray(item)) return h("div", { class: "item" }, item);
    return h("div", { class: "item" }, item.icon && h("span", { class: `mark ${tone(item.tone) || ""}` }, icon(item.icon)), words(item), ending(item));
  })) : empty(options.empty);
  function timeline(all, draw, options = {}) {
    const moments = all.map(row => draw(row)).sort((a, b) => (day(a.date) || Infinity) - (day(b.date) || Infinity));
    return moments.length ? h("div", { class: "timeline" }, moments.map(item => h("div", { class: `moment ${tone(item.tone) || ""}` },
      h("time", {}, h("b", {}, day(item.date) ? date(item.date, { day: "numeric" }) : "–"), day(item.date) && date(item.date, { month: "short" })), h("i", { "aria-hidden": "true" }),
      h("div", {}, words(item), day(item.date) && badge(when(item.date), tone(item.tone)), ending(item))))) : empty(options.empty);
  }
  function progress(value, max, label) {
    const part = Math.min(1, Math.max(0, Number(value) / (Number(max) || 1) || 0));
    return h("div", { class: "progress", role: "progressbar", "aria-valuenow": Math.round(part * 100), "aria-valuemin": 0, "aria-valuemax": 100, "aria-label": label }, h("span", {}, h("span", {}, label), h("span", {}, `${Math.round(part * 100)}%`)), h("i", {}, h("i", { style: { width: `${part * 100}%` } })));
  }
  const field = (label, input, hint) => h("label", { class: "field" }, h("span", {}, label), input, hint && h("small", { class: "dim" }, hint));
  function search(placeholder, action) {
    return h("label", { class: "find" }, icon("search"), h("input", { type: "search", placeholder, "aria-label": placeholder, oninput: event => action(event.target.value.trim().toLowerCase()) }));
  }
  function tabs(choices) {
    const place = h("div", {}), bar = h("div", { class: "tabs", role: "tablist" });
    const open = at => { [...bar.children].forEach((tab, index) => tab.setAttribute("aria-selected", String(index === at))); place.replaceChildren(h("div", { class: "stack" }, choices[at].show())); };
    bar.append(...choices.map((choice, at) => h("button", { type: "button", role: "tab", onclick: () => open(at) }, choice.label)));
    if (choices.length) open(0);
    return h("div", { class: "stack" }, h("div", {}, bar), place);
  }
  function toast(message) {
    for (const old of document.querySelectorAll(".toast")) old.remove();
    const note = h("div", { class: "toast", role: "status" }, h("span", {}, message), h("button", { type: "button", "aria-label": "Dismiss", onclick: () => note.remove() }, "×"));
    document.body.append(note); setTimeout(() => note.remove(), 6000);
  }
  // Chart.js with the screen's own colours and type, redrawn when the theme changes.
  function chart(options) {
    const { type = "bar", labels = [], height = 260 } = options;
    const series = (options.series || [{ name: options.label || "", values: options.values || [] }]);
    const place = h("div", { class: "chart", style: { height: `${height}px` }, role: "img", "aria-label": options.label || `${series.map(one => one.name).join(", ")}: ${labels.map((label, at) => `${label} ${series[0] ? series[0].values[at] : ""}`).join(", ")}`.slice(0, 300) });
    let drawn = null;
    const draw = () => {
      if (!window.Chart) return;
      if (drawn && !place.isConnected) { drawn.destroy(); charts.delete(draw); return; }
      const value = name => getComputedStyle(root).getPropertyValue(name).trim();
      const canvas = document.createElement("canvas"); if (drawn) drawn.destroy(); place.replaceChildren(canvas);
      const colours = ["--accent", "--two", "--three", "--four", "--five"].map(value), round = type === "doughnut" || type === "pie", area = type === "area";
      const say = item => options.show ? options.show(item) : number(item), dim = value("--dim"), font = { family: value("--text"), size: 13 };
      const scale = { border: { display: false }, ticks: { color: dim, font, maxRotation: 0 } };
      drawn = new window.Chart(canvas, { type: area ? "line" : type,
        data: { labels, datasets: series.map((one, at) => ({ label: one.name, data: one.values, borderRadius: 8, maxBarThickness: 44, borderSkipped: false, tension: .35, pointRadius: 0, pointHoverRadius: 5, fill: area,
          borderWidth: round ? 3 : type === "bar" ? 0 : 2.5, borderColor: round ? value("--surface") : colours[at % 5], backgroundColor: round ? labels.map((_, slice) => colours[slice % 5]) : area ? `color-mix(in srgb, ${colours[at % 5]} 22%, transparent)` : colours[at % 5] })) },
        options: { responsive: true, maintainAspectRatio: false, animation: root.dataset.reduceMotion === "true" ? false : { duration: 600 }, cutout: round ? "68%" : undefined, indexAxis: options.sideways ? "y" : "x", interaction: round ? undefined : { mode: "index", intersect: false },
          scales: round ? {} : { x: { ...scale, grid: { display: false } }, y: { ...scale, beginAtZero: true, grid: { color: value("--line") }, ticks: { ...scale.ticks, maxTicksLimit: 5, callback: options.sideways ? undefined : say, precision: 0 } } },
          plugins: { legend: { display: round || series.length > 1, position: round ? "right" : "bottom", labels: { color: value("--fg"), font, usePointStyle: true, pointStyle: "circle", boxHeight: 7 } },
            tooltip: { backgroundColor: value("--fg"), titleColor: value("--bg"), bodyColor: value("--bg"), padding: 10, cornerRadius: 8, callbacks: { label: item => ` ${item.dataset.label ? `${item.dataset.label}: ` : ""}${say(item.raw)}` } } } } });
    };
    charts.add(draw); requestAnimationFrame(draw);
    if (document.fonts && document.fonts.ready) document.fonts.ready.then(() => { if (drawn && place.isConnected) draw(); });
    return place;
  }
  const card = (heading, ...content) => h("section", { class: "card" }, heading && h("h2", {}, heading), content);
  const badge = (label, tone) => h("span", { class: `badge ${tone || ""}` }, label);
  // Models often pass a finished ui.empty(...) where words are expected; never nest them.
  const empty = (message, picture) => message instanceof Node ? message
    : h("div", { class: "notice" }, icon(picture || "inbox"), h("p", {}, message || "Nothing to show yet."));
  // Pressing twice while a service answers would ask for the same change twice.
  function button(label, action, options = {}) {
    const made = h("button", { type: "button", class: ["primary", "quiet", "danger"].filter(name => options[name]).join(" ") || null, onclick: async event => {
      if (!action) return;
      made.disabled = true;
      try { await action(event); }
      catch (error) {
        // A press must never fail in silence. "No" is the person's own choice, not a fault.
        const said = String(error && error.message || error);
        if (/^(You chose not to do this|Nobody answered)/.test(said)) { toast(said); return; }
        toast("That did not work. Press “Ask Sovra to fix it” above.");
        throw error;
      }
      finally { made.disabled = false; }
    } }, options.icon && icon(options.icon), label);
    return made;
  }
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
    return h("div", { class: "board" }, columns.map(([name, group]) => h("section", {}, h("h3", {}, name, badge(group.length)), group.map(row => h("div", { class: "card" }, draw(row))))));
  }
  // Every place filled by `load`, so it can be filled again after a change.
  // The person's own things (books, spending, tasks), worked with by clicking: add,
  // change, tick and remove, kept with sovra.remember. One call instead of hand-made
  // forms, which smaller models often get wrong.
  async function entries(where, options = {}) {
    const place = find(where), key = options.key || "entries";
    const fields = (options.fields || ["title"]).map(f => typeof f === "string" ? { name: f } : f).map(f => ({ ...f, label: f.label || title(f.name) }));
    const kept = (await sovra.recall()) || {};
    const items = Array.isArray(kept[key]) ? kept[key] : (kept[key] = []);
    let editing = null, removing = null, query = "";
    // Typing keeps the box: only the list under it is drawn again.
    const finder = options.search && search(options.search === true ? "Search" : options.search, text => { query = text; drawList(); });
    const listPlace = h("div", {});
    const save = async () => { await sovra.remember(kept); draw(); };
    const input = (f, value) => {
      const common = { name: f.name, "aria-label": f.label, required: f.required || null, placeholder: f.placeholder || null };
      if (f.choices) return h("select", common, f.choices.map(choice => h("option", { value: choice, selected: value === choice || null }, choice)));
      if (f.type === "long") return h("textarea", { ...common, value: value ?? "" });
      return h("input", { ...common, type: f.type || "text", value: value ?? "", step: f.type === "number" ? "any" : null });
    };
    const form = item => h("form", { class: "card", onsubmit: async event => {
      event.preventDefault();
      const values = Object.fromEntries(fields.map(f => {
        const raw = event.target.elements[f.name].value;
        return [f.name, f.type === "number" ? (raw === "" ? null : Number(raw)) : raw.trim()];
      }));
      if (item) Object.assign(item, values); else items.unshift({ id: `${Date.now()}`, ...values });
      editing = null; await save(); toast(item ? "Saved" : "Added");
    } }, fields.map(f => field(f.label, input(f, item ? item[f.name] : f.value), f.hint)),
      h("div", { class: "row" }, h("button", { type: "submit", class: "primary" }, item ? "Save" : (options.add || "Add")), button("Cancel", () => { editing = null; draw(); }, { quiet: true })));
    const describe = item => {
      if (options.show) return options.show(item);
      const rest = fields.slice(1).map(f => item[f.name]).filter(value => value !== null && value !== undefined && value !== "");
      return { title: item[fields[0].name] || "Untitled", note: rest.length ? rest.join(" · ") : null };
    };
    const row = item => {
      if (editing === item.id) return form(item);
      const shown = describe(item), done = options.done;
      const tick = done && h("input", { type: "checkbox", checked: Boolean(item[done]), "aria-label": `${shown.title}: ${options.doneLabel || "Done"}`, onchange: async event => { item[done] = event.target.checked; await save(); } });
      const actions = [...(shown.actions || []),
        button("Change", () => { editing = item.id; removing = null; draw(); }, { quiet: true }),
        button(removing === item.id ? "Press again to remove" : "Remove", async () => {
          if (removing !== item.id) { removing = item.id; draw(); return; }
          items.splice(items.indexOf(item), 1); removing = null; await save(); toast("Removed");
        }, { quiet: true, danger: removing === item.id })];
      return h("div", { class: `item ${done && item[done] ? "dim" : ""}` }, tick, shown.icon && h("span", { class: `mark ${tone(shown.tone) || ""}` }, icon(shown.icon)), words(shown), ending({ ...shown, actions }));
    };
    function drawList() {
      const matches = item => !query || fields.some(f => String(item[f.name] ?? "").toLowerCase().includes(query));
      const visible = items.filter(item => (!options.filter || options.filter(item)) && matches(item));
      listPlace.replaceChildren(visible.length ? h("div", { class: "list" }, visible.map(row))
        : empty(query ? "Nothing matches that search." : options.empty || "Nothing here yet. Press the button above to add the first one."));
    }
    function draw() {
      drawList();
      show(place,
        options.summary && options.summary(items),
        editing === "new" ? form(null) : button(options.add || "Add", () => { editing = "new"; removing = null; draw(); }, { primary: true, icon: "plus" }),
        items.length > 0 && finder, listPlace);
      seen.add(place);
    }
    draw();
    return items;
  }
  const loads = new Map(); let started = 0, whole = null, markup = [];
  // Loads, shows progress, and on failure says so with a way to try again.
  async function load(where, get, draw) {
    const place = find(where);
    loads.set(place, () => load(where, get, draw)); started++;
    if (!seen.has(place)) place.replaceChildren(h("div", { class: "wait", role: "status", "aria-label": "Loading" }, h("i"), h("i"), h("i")));
    try { const content = draw(await get()); show(place, content); seen.add(place); }
    catch (error) {
      show(place, h("div", { class: "notice", role: "alert" }, icon("triangle-alert"), h("p", {}, error.message || "This could not be loaded."), button("Try again", () => load(where, get, draw))));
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
  window.alert = toast;
  return Object.freeze({ h, show, load, entries, refresh, start, icon, header, section, hero, list, timeline, progress, field, search, tabs, toast, chart, when, rows, table, stat, card, badge, empty, button, bars, line, board, date, number, money, daysUntil, title });
})();
