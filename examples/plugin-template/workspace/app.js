"use strict";
const companies = { ACORN: "Acorn", HARBOR: "Harbor", MEADOW: "Meadow" };
const $ = id => document.getElementById(id);
let revision = 0;
let state = { symbol: "ACORN", range: 30, watchlist: [], notes: "", average: false, volume: true };
let saves = Promise.resolve();
let ready = false;
let visibleSeries = [];
let selectedCandle = 0;
let noteTimer;
function prices(symbol) {
  const seed = Object.keys(companies).indexOf(symbol) + 1;
  const close = day => Math.round((40 + seed * 20 + day * .18 + Math.sin(day / (seed + 2)) * 5) * 100) / 100;
  return Array.from({ length: 90 }, (_, day) => {
    const value = close(day), open = close(day - 1) + Math.sin(day * 1.7) * .7;
    return { date: new Date(Date.UTC(2026, 0, day + 1)).toISOString().slice(0, 10), value, open,
      high: Math.max(open, value) + .5 + Math.abs(Math.sin(day)) * 1.2,
      low: Math.min(open, value) - .5 - Math.abs(Math.cos(day)) * 1.2,
      volume: Math.round(120000 + Math.abs(Math.sin(day * .7 + seed)) * 680000) };
  });
}
function svg(name, attributes = {}, text) {
  const node = document.createElementNS("http://www.w3.org/2000/svg", name);
  for (const [key, value] of Object.entries(attributes)) node.setAttribute(key, value);
  if (text !== undefined) node.textContent = text;
  return node;
}
function inspectCandle(index) {
  if (!visibleSeries.length) return;
  selectedCandle = Math.max(0, Math.min(visibleSeries.length - 1, index));
  const point = visibleSeries[selectedCandle];
  $("candle-detail").textContent = `${point.date} · Open ${point.open.toFixed(2)} · High ${point.high.toFixed(2)} · Low ${point.low.toFixed(2)} · Close ${point.value.toFixed(2)} · Volume ${(point.volume / 1000).toFixed(0)}K`;
  const marker = $("crosshair");
  if (marker) { const x = 24 + (selectedCandle + .5) * 706 / visibleSeries.length; marker.setAttribute("x1", x); marker.setAttribute("x2", x); }
}

function render() {
  const active = document.activeElement;
  const focusedWatch = active?.dataset.watchSymbol, focusedAction = active?.dataset.watchAction;
  const addingWatch = active === $("watch");
  $("symbol").value = state.symbol; $("range").value = String(state.range); $("average").checked = state.average; $("volume").checked = state.volume;
  const series = prices(state.symbol).slice(-state.range);
  visibleSeries = series;
  const values = series.map(point => point.value);
  const low = Math.min(...series.map(point => point.low)) - 1, high = Math.max(...series.map(point => point.high)) + 1;
  const x = index => 24 + (index + .5) * 706 / series.length;
  const bottom = state.volume ? 268 : 328;
  const y = value => bottom - (value - low) / (high - low) * (bottom - 24);
  const chart = $("chart"); chart.replaceChildren();
  chart.append(svg("desc", { id: "chart-description" }, `${companies[state.symbol]} sample candlesticks over ${state.range} days. Each candle shows open, high, low and close. Use arrow keys to inspect prices; a price history table follows the chart.`));
  for (let tick = 0; tick <= 4; tick++) {
    const value = low + (high - low) * tick / 4, at = y(value);
    chart.append(svg("line", { x1: 24, x2: 730, y1: at, y2: at, class: "chart-grid" }), svg("text", { x: 742, y: at + 4, class: "chart-label" }, value.toFixed(2)));
  }
  const width = Math.max(2, 706 / series.length * .65), maxVolume = Math.max(...series.map(point => point.volume));
  series.forEach((point, index) => {
    const color = point.value >= point.open ? "var(--sovra-positive, var(--sovra-chart-one, currentColor))" : "var(--sovra-negative, var(--sovra-chart-two, GrayText))";
    const candle = svg("g", { class: "candle" });
    candle.append(svg("line", { x1: x(index), x2: x(index), y1: y(point.high), y2: y(point.low), stroke: color, "stroke-width": 1.5 }),
      svg("rect", { x: x(index) - width / 2, y: Math.min(y(point.open), y(point.value)), width, height: Math.max(1.5, Math.abs(y(point.open) - y(point.value))), fill: color }));
    chart.append(candle);
    if (state.volume) chart.append(svg("rect", { class: "volume-bar", x: x(index) - width / 2, y: 338 - point.volume / maxVolume * 48, width, height: point.volume / maxVolume * 48, fill: color, opacity: .5 }));
  });
  if (state.average) {
    const averages = values.map((_, index) => { const group = values.slice(Math.max(0, index - 6), index + 1); return group.reduce((a, b) => a + b, 0) / group.length; });
    chart.append(svg("path", { class: "moving-average", d: averages.map((value, index) => `${index ? "L" : "M"}${x(index)},${y(value)}`).join(" "), fill: "none", stroke: "var(--sovra-primary, Highlight)", "stroke-width": 2 }));
  }
  chart.append(svg("line", { id: "crosshair", x1: x(series.length - 1), x2: x(series.length - 1), y1: 20, y2: 340, class: "chart-crosshair" }),
    svg("text", { x: 24, y: 365, class: "chart-label" }, series[0].date), svg("text", { x: 730, y: 365, "text-anchor": "end", class: "chart-label" }, series.at(-1).date));
  inspectCandle(series.length - 1);
  $("zoom-in").disabled = !ready || state.range === 7;
  $("zoom-out").disabled = !ready || state.range === 90;
  $("chart-title").textContent = companies[state.symbol]; $("price").textContent = `$${values.at(-1).toFixed(2)} · sample closing price`;
  $("watch").disabled = state.watchlist.includes(state.symbol) || !ready;
  $("watchlist").replaceChildren(); $("empty-watch").hidden = state.watchlist.length > 0;
  for (const symbol of state.watchlist) {
    const item = document.createElement("li"), row = document.createElement("div"), open = document.createElement("button"), remove = document.createElement("button");
    row.className = "row"; open.textContent = companies[symbol]; open.onclick = () => { state.symbol = symbol; render(); save(); };
    remove.textContent = "Remove"; remove.setAttribute("aria-label", `Remove ${companies[symbol]} from watchlist`); remove.onclick = () => { state.watchlist = state.watchlist.filter(value => value !== symbol); render(); save(); };
    open.dataset.watchSymbol = symbol; open.dataset.watchAction = "open";
    remove.dataset.watchSymbol = symbol; remove.dataset.watchAction = "remove";
    row.append(open, remove); item.append(row); $("watchlist").append(item);
  }
  $("prices").replaceChildren();
  for (const point of series.slice(-7)) { const row = document.createElement("tr"); for (const value of [point.date, ...[point.open, point.high, point.low, point.value].map(value => value.toFixed(2))]) { const cell = document.createElement("td"); cell.textContent = value; row.append(cell); } $("prices").append(row); }
  // Replacing a focused row or disabling Add must leave a usable keyboard target.
  if (addingWatch || focusedWatch) {
    const symbol = addingWatch ? state.symbol : focusedWatch, action = addingWatch ? "open" : focusedAction;
    const buttons = [...$("watchlist").querySelectorAll("button")];
    const target = buttons.find(button => button.dataset.watchSymbol === symbol && button.dataset.watchAction === action)
      || buttons.find(button => button.dataset.watchAction === "open") || $("watch");
    target.focus();
  }
}
function save() {
  if (!ready) return;
  state.notes = $("notes").value;
  const snapshot = structuredClone(state);
  saves = saves.catch(() => {}).then(async () => {
    $("status").textContent = "Saving…";
    try { const saved = await sovra.saveState(snapshot, revision); revision = saved.revision; $("status").textContent = "Saved on this computer."; $("error").textContent = ""; }
    catch (error) { $("status").textContent = "Your changes are still on screen."; $("error").textContent = error.message; }
  });
}
$("symbol").onchange = event => { state.symbol = event.target.value; render(); save(); };
$("range").onchange = event => { state.range = Number(event.target.value); render(); save(); };
$("chart").onpointermove = event => {
  const bounds = $("chart").getBoundingClientRect();
  const position = (event.clientX - bounds.left) / bounds.width * 800;
  inspectCandle(Math.floor((position - 24) / 706 * visibleSeries.length));
};
$("chart").onkeydown = event => {
  if (["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) {
    event.preventDefault();
    inspectCandle(event.key === "Home" ? 0 : event.key === "End" ? visibleSeries.length - 1 : selectedCandle + (event.key === "ArrowLeft" ? -1 : 1));
  }
};
$("zoom-in").onclick = () => { state.range = state.range === 90 ? 30 : 7; render(); save(); };
$("zoom-out").onclick = () => { state.range = state.range === 7 ? 30 : 90; render(); save(); };
$("chart-reset").onclick = () => { state.range = 30; render(); save(); };
$("volume").onchange = event => { state.volume = event.target.checked; render(); save(); };
$("notes").oninput = () => { clearTimeout(noteTimer); $("status").textContent = "Unsaved notes…"; noteTimer = setTimeout(save, 600); };
$("average").onchange = event => { state.average = event.target.checked; render(); save(); };
$("watch").onclick = () => { if (!state.watchlist.includes(state.symbol)) state.watchlist.push(state.symbol); render(); save(); };
$("save").onclick = () => { clearTimeout(noteTimer); save(); };
for (const id of ["symbol", "range", "average", "volume", "zoom-in", "zoom-out", "chart-reset", "watch", "save", "notes"]) $(id).disabled = true;
(async () => {
  try {
    const saved = await sovra.readState(); revision = saved.revision; const value = saved.value;
    state = { symbol: Object.hasOwn(companies, value.symbol) ? value.symbol : "ACORN", range: [7, 30, 90].includes(value.range) ? value.range : 30, average: value.average === true, volume: value.volume !== false, watchlist: Array.isArray(value.watchlist) ? [...new Set(value.watchlist.filter(symbol => Object.hasOwn(companies, symbol)))] : [], notes: typeof value.notes === "string" ? value.notes.slice(0, 12000) : "" };
    ready = true; $("notes").value = state.notes; for (const id of ["symbol", "range", "average", "volume", "chart-reset", "save", "notes"]) $(id).disabled = false;
    $("status").textContent = "Ready · sample data from January–March 2026."; render();
  } catch (error) { $("error").textContent = error.message; $("status").textContent = "Your saved workspace has not been changed. Choose Reopen to try again."; }
})();
