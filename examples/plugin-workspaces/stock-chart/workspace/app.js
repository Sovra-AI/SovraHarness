"use strict";
const companies = { ACORN: "Acorn", HARBOR: "Harbor", MEADOW: "Meadow" };
const $ = id => document.getElementById(id);
let revision = 0;
let state = { symbol: "ACORN", range: 30, watchlist: [], notes: "", average: false };
let saves = Promise.resolve();
let ready = false;
function prices(symbol) {
  const seed = Object.keys(companies).indexOf(symbol) + 1;
  return Array.from({ length: 90 }, (_, day) => ({ date: new Date(Date.UTC(2026, 0, day + 1)).toISOString().slice(0, 10), value: Math.round((40 + seed * 20 + day * .18 + Math.sin(day / (seed + 2)) * 5) * 100) / 100 }));
}
function render() {
  const active = document.activeElement;
  const focusedWatch = active?.dataset.watchSymbol, focusedAction = active?.dataset.watchAction;
  const addingWatch = active === $("watch");
  $("symbol").value = state.symbol; $("range").value = String(state.range); $("average").checked = state.average;
  const series = prices(state.symbol).slice(-state.range);
  const values = series.map(point => point.value);
  const low = Math.min(...values) - 2, high = Math.max(...values) + 2;
  const x = index => 20 + index / Math.max(1, series.length - 1) * 760;
  const y = value => 280 - (value - low) / (high - low) * 260;
  const chart = $("chart"); chart.replaceChildren();
  const desc = document.createElementNS("http://www.w3.org/2000/svg", "desc");
  desc.id = "chart-description"; desc.textContent = `${companies[state.symbol]} sample prices over ${state.range} days, from ${series[0].value.toFixed(2)} to ${series.at(-1).value.toFixed(2)}. Recent values are in More tools.`; chart.append(desc);
  function line(points, color) {
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", points.map((value, index) => `${index ? "L" : "M"}${x(index)},${y(value)}`).join(" "));
    path.setAttribute("fill", "none"); path.setAttribute("stroke", color); path.setAttribute("stroke-width", "2"); chart.append(path);
  }
  line(values, "var(--sovra-chart-one, currentColor)");
  if (state.average) line(values.map((_, index) => { const group = values.slice(Math.max(0, index - 6), index + 1); return group.reduce((a, b) => a + b, 0) / group.length; }), "var(--sovra-chart-two, GrayText)");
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
  for (const point of series.slice(-7)) { const row = document.createElement("tr"); for (const value of [point.date, `$${point.value.toFixed(2)}`]) { const cell = document.createElement("td"); cell.textContent = value; row.append(cell); } $("prices").append(row); }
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
  const snapshot = structuredClone(state);
  saves = saves.catch(() => {}).then(async () => {
    $("status").textContent = "Saving…";
    try { const saved = await sovra.saveState(snapshot, revision); revision = saved.revision; $("status").textContent = "Saved on this computer."; $("error").textContent = ""; }
    catch (error) { $("status").textContent = "Your changes are still on screen."; $("error").textContent = error.message; }
  });
}
$("symbol").onchange = event => { state.symbol = event.target.value; render(); save(); };
$("range").onchange = event => { state.range = Number(event.target.value); render(); save(); };
$("average").onchange = event => { state.average = event.target.checked; render(); save(); };
$("watch").onclick = () => { if (!state.watchlist.includes(state.symbol)) state.watchlist.push(state.symbol); render(); save(); };
$("save").onclick = () => { state.notes = $("notes").value; save(); };
for (const id of ["symbol", "range", "average", "watch", "save", "notes"]) $(id).disabled = true;
(async () => {
  try {
    const saved = await sovra.readState(); revision = saved.revision; const value = saved.value;
    state = { symbol: Object.hasOwn(companies, value.symbol) ? value.symbol : "ACORN", range: [7, 30, 90].includes(value.range) ? value.range : 30, average: value.average === true, watchlist: Array.isArray(value.watchlist) ? [...new Set(value.watchlist.filter(symbol => Object.hasOwn(companies, symbol)))] : [], notes: typeof value.notes === "string" ? value.notes.slice(0, 12000) : "" };
    ready = true; $("notes").value = state.notes; for (const id of ["symbol", "range", "average", "save", "notes"]) $(id).disabled = false;
    $("status").textContent = "Ready · sample data from January–March 2026."; render();
  } catch (error) { $("error").textContent = error.message; $("status").textContent = "Your saved workspace has not been changed. Choose Reopen to try again."; }
})();
