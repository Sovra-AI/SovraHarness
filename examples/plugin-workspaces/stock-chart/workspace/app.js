"use strict";
const companies = { ACORN: "Acorn", HARBOR: "Harbor", MEADOW: "Meadow" };
const $ = id => document.getElementById(id);
let revision = 0;
let state = { symbol: "ACORN", range: 30, watchlist: [], notes: "", average: false, volume: true, marks: [], orders: [] };
let saves = Promise.resolve();
let ready = false;
let visibleSeries = [];
let selectedCandle = 0;
let noteTimer;
let pendingOrder = null;
const dollars = cents => new Intl.NumberFormat("en-US", { style: "currency", currency: "USD" }).format(cents / 100);
const priceCents = symbol => Math.round(prices(symbol).at(-1).value * 100);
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
  $("chart-title").textContent = `${state.symbol} · ${companies[state.symbol]}`; $("price").textContent = `$${values.at(-1).toFixed(2)}`;
  const change = values.at(-1) - prices(state.symbol).at(-2).value;
  $("price-change").textContent = `${change >= 0 ? "+" : ""}${change.toFixed(2)} (${(change / prices(state.symbol).at(-2).value * 100).toFixed(2)}%)`;
  $("price-change").className = change >= 0 ? "positive" : "negative";
  for (const mark of state.marks.filter(mark => mark.symbol === state.symbol)) {
    if (mark.price >= low && mark.price <= high) chart.append(svg("line", { x1: 24, x2: 730, y1: y(mark.price), y2: y(mark.price), class: "price-mark" }));
  }
  $("undo-mark").disabled = !ready || !state.marks.some(mark => mark.symbol === state.symbol);
  $("mark-price").disabled = !ready || state.marks.length >= 24;
  $("watch").disabled = state.watchlist.includes(state.symbol) || !ready;
  $("watchlist").replaceChildren(); $("empty-watch").hidden = state.watchlist.length > 0;
  for (const symbol of state.watchlist) {
    const item = document.createElement("li"), row = document.createElement("div"), open = document.createElement("button"), remove = document.createElement("button");
    row.className = "watch-row"; open.className = "watch-open"; open.textContent = companies[symbol]; open.onclick = () => { state.symbol = symbol; render(); save(); };
    remove.className = "watch-remove"; remove.textContent = "×"; remove.setAttribute("aria-label", `Remove ${companies[symbol]} from watchlist`); remove.onclick = () => { state.watchlist = state.watchlist.filter(value => value !== symbol); render(); save(); };
    open.dataset.watchSymbol = symbol; open.dataset.watchAction = "open";
    remove.dataset.watchSymbol = symbol; remove.dataset.watchAction = "remove";
    const quote = document.createElement("span"), last = prices(symbol).at(-1).value, previous = prices(symbol).at(-2).value;
    quote.className = "watch-quote";
    const price = document.createElement("span"), change = document.createElement("span");
    price.textContent = `$${last.toFixed(2)}`; change.textContent = `${last >= previous ? "+" : ""}${((last - previous) / previous * 100).toFixed(2)}%`; change.className = last >= previous ? "positive" : "negative";
    quote.append(price, change); row.append(open, quote, remove); item.append(row); $("watchlist").append(item);
  }
  $("prices").replaceChildren();
  for (const point of series.slice(-7)) { const row = document.createElement("tr"); for (const value of [point.date, ...[point.open, point.high, point.low, point.value].map(value => value.toFixed(2))]) { const cell = document.createElement("td"); cell.textContent = value; row.append(cell); } $("prices").append(row); }
  renderPractice();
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
$("chart-focus").onclick = () => $("chart").focus();
$("mark-price").onclick = () => {
  if (!ready || state.marks.length >= 24 || !visibleSeries[selectedCandle]) return;
  state.marks.push({ symbol: state.symbol, price: visibleSeries[selectedCandle].value }); render(); save();
};
$("undo-mark").onclick = () => {
  const index = state.marks.findLastIndex(mark => mark.symbol === state.symbol);
  if (index >= 0) { state.marks.splice(index, 1); render(); save(); }
};
$("chart-reset").onclick = () => { state.range = 30; render(); save(); };
$("volume").onchange = event => { state.volume = event.target.checked; render(); save(); };
$("notes").oninput = () => { clearTimeout(noteTimer); $("status").textContent = "Unsaved notes…"; noteTimer = setTimeout(save, 600); };
$("average").onchange = event => { state.average = event.target.checked; render(); save(); };
$("watch").onclick = () => { if (!state.watchlist.includes(state.symbol)) state.watchlist.push(state.symbol); render(); save(); };
$("save").onclick = () => { clearTimeout(noteTimer); save(); };

function portfolio(orders = state.orders) {
  let cash = 10_000_000;
  const holdings = Object.fromEntries(Object.keys(companies).map(symbol => [symbol, 0]));
  for (const order of orders) {
    const direction = order.side === "buy" ? 1 : -1;
    cash -= direction * order.quantity * order.price;
    holdings[order.symbol] += direction * order.quantity;
  }
  return { cash, holdings, equity: cash + Object.keys(holdings).reduce((sum, symbol) => sum + holdings[symbol] * priceCents(symbol), 0) };
}
function validOrders(value) {
  const orders = [];
  if (!Array.isArray(value)) return orders;
  for (const order of value.slice(0, 100)) {
    if (!order || !Object.hasOwn(companies, order.symbol) || !["buy", "sell"].includes(order.side) || !Number.isSafeInteger(order.quantity) || order.quantity < 1 || order.quantity > 10000 || !Number.isSafeInteger(order.price) || order.price < 1 || order.price > 100_000_000) continue;
    const account = portfolio(orders);
    if ((order.side === "buy" && order.quantity * order.price > account.cash) || (order.side === "sell" && order.quantity > account.holdings[order.symbol])) continue;
    orders.push({ symbol: order.symbol, side: order.side, quantity: order.quantity, price: order.price });
  }
  return orders;
}
function renderPractice() {
  const account = portfolio();
  $("account").textContent = `Cash ${dollars(account.cash)} · Account ${dollars(account.equity)}`;
  $("order-quote").textContent = `${state.symbol} · ${dollars(priceCents(state.symbol))} per share · ${account.holdings[state.symbol]} held`;
  $("review-order").disabled = !ready || state.orders.length >= 100;
  $("orders").replaceChildren(); $("empty-orders").hidden = state.orders.length > 0;
  for (const order of [...state.orders].reverse()) {
    const row = document.createElement("tr");
    for (const text of [order.symbol, order.side === "buy" ? "Buy" : "Sell", order.quantity, dollars(order.price), dollars(order.price * order.quantity)]) { const cell = document.createElement("td"); cell.textContent = text; row.append(cell); }
    $("orders").append(row);
  }
  if (state.orders.length >= 100) $("order-status").textContent = "This practice account has reached its 100-order limit. Your history is saved.";
}
function reviewOrder() {
  if (!ready || state.orders.length >= 100) return;
  const quantity = Number($("order-quantity").value), side = $("order-side").value, account = portfolio();
  if (!Number.isSafeInteger(quantity) || quantity < 1 || quantity > 10000) { $("order-status").textContent = "Choose a whole number of shares, from 1 to 10,000."; $("order-quantity").focus(); return; }
  const price = priceCents(state.symbol);
  if (side === "buy" && quantity * price > account.cash) { $("order-status").textContent = "There isn’t enough sample money for this order. Choose fewer shares."; return; }
  if (side === "sell" && quantity > account.holdings[state.symbol]) { $("order-status").textContent = `You hold ${account.holdings[state.symbol]} shares of ${state.symbol}. Choose that number or fewer.`; return; }
  pendingOrder = { symbol: state.symbol, side, quantity, price };
  $("order-summary").textContent = `${side === "buy" ? "Buy" : "Sell"} ${quantity} ${state.symbol} at ${dollars(price)} each — ${dollars(price * quantity)} in sample money. No real order will be placed.`;
  $("order-entry").hidden = true; $("order-review").hidden = false; $("confirm-order").focus();
}
$("order-quantity").onfocus = event => event.target.select();
$("review-order").onclick = reviewOrder;
$("cancel-order").onclick = () => { pendingOrder = null; $("order-entry").hidden = false; $("order-review").hidden = true; $("review-order").focus(); };
$("confirm-order").onclick = () => {
  if (!pendingOrder || !ready || state.orders.length >= 100) return;
  state.orders.push(pendingOrder); pendingOrder = null;
  $("order-entry").hidden = false; $("order-review").hidden = true;
  $("order-status").textContent = "Practice order added. Check the save status before closing.";
  renderPractice(); save(); $("review-order").focus();
};
for (const button of document.querySelectorAll(".market-tabs button")) button.onclick = () => {
  document.querySelector("main").dataset.panel = button.dataset.panel;
  for (const each of document.querySelectorAll(".market-tabs button")) each.setAttribute("aria-pressed", String(each === button));
};

for (const id of ["symbol", "range", "average", "volume", "zoom-in", "zoom-out", "chart-reset", "watch", "save", "notes", "mark-price", "undo-mark", "review-order"]) $(id).disabled = true;
(async () => {
  try {
    const saved = await sovra.readState(); revision = saved.revision; const value = saved.value;
    state = { symbol: Object.hasOwn(companies, value.symbol) ? value.symbol : "ACORN", range: [7, 30, 90].includes(value.range) ? value.range : 30, average: value.average === true, volume: value.volume !== false, watchlist: Array.isArray(value.watchlist) ? [...new Set(value.watchlist.filter(symbol => Object.hasOwn(companies, symbol)))] : [], notes: typeof value.notes === "string" ? value.notes.slice(0, 12000) : "", marks: Array.isArray(value.marks) ? value.marks.filter(mark => mark && Object.hasOwn(companies, mark.symbol) && Number.isFinite(mark.price) && mark.price > 0 && mark.price < 1000000).slice(0, 24).map(mark => ({ symbol: mark.symbol, price: mark.price })) : [], orders: validOrders(value.orders) };
    ready = true; $("notes").value = state.notes; for (const id of ["symbol", "range", "average", "volume", "chart-reset", "save", "notes", "review-order"]) $(id).disabled = false;
    $("status").textContent = "Ready · sample data from January–March 2026."; render();
  } catch (error) { $("error").textContent = error.message; $("status").textContent = "Your saved workspace has not been changed. Choose Reopen to try again."; }
})();
